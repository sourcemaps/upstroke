use super::*;

fn names_a_repair(label: &str) -> bool {
    label.contains("/r3/") || label.contains("/r4/") || label.contains("/r5/")
}

#[test]
fn every_seeded_census_publishes_a_repair_and_releases_its_lineage_lease() {
    let members = family();
    for member in members.iter().filter(|member| member.restricted) {
        let census = member.census;
        let accepted = census.accepted_labels();
        assert!(
            accepted.iter().any(|label| {
                label.starts_with("merge_prepared/fast/match/") && names_a_repair(label)
            }),
            "{}: a repair's publication is accepted somewhere; the accepted publications are {:?}",
            member.name,
            accepted
                .iter()
                .filter(|label| label.starts_with("merge_prepared/"))
                .collect::<Vec<_>>()
        );
        let mut released = 0;
        for transition in census.transitions() {
            let label = &*transition.label;
            if !(label.starts_with("task_merged/") && names_a_repair(label)) {
                continue;
            }
            let TransitionOutcome::Accepted { to } = transition.outcome else {
                continue;
            };
            let from = &census.states()[transition.from].fold;
            let landed = &census.states()[to].fold;
            let candidate = from
                .transaction()
                .map(|transaction| transaction.candidate.key)
                .unwrap_or_else(|| {
                    panic!(
                        "{}: state {} accepted `{label}` with no transaction open",
                        member.name, transition.from
                    )
                });
            let root = from
                .registry()
                .and_then(|registry| registry.get(candidate))
                .and_then(|entry| entry.lineage)
                .map(|lineage| lineage.root)
                .unwrap_or_else(|| {
                    panic!(
                        "{}: state {} merged `{label}` for a candidate with no lineage",
                        member.name, transition.from
                    )
                });
            let holds = |fold: &TopologyFold| {
                fold.leases().is_some_and(|leases| {
                    leases.lineages().iter().any(|lineage| lineage.root == root)
                })
            };
            assert!(
                holds(from),
                "{}: state {} held no lineage lease for root {} before its repair merged",
                member.name,
                transition.from,
                root.0
            );
            assert!(
                !holds(landed),
                "{}: state {to} still holds the lineage lease for root {} after its repair merged",
                member.name,
                root.0
            );
            assert_eq!(
                landed.task_state(root),
                Some(TaskState::Merged),
                "{}: state {to}: the repair's publication satisfies its root",
                member.name
            );
            released += 1;
        }
        assert!(
            released > 0,
            "{}: a repair's merge is accepted somewhere and releases its lineage lease",
            member.name
        );
        let refused = census.refused_labels();
        assert!(
            refused
                .iter()
                .any(|label| label.starts_with("merge_prepared/fast/self-satisfies/")),
            "{}: a repair's publication settling the repair alone was offered and refused",
            member.name
        );
        assert!(
            !accepted
                .iter()
                .any(|label| label.starts_with("merge_prepared/fast/self-satisfies/")),
            "{}: a publication settling a repair alone was accepted somewhere",
            member.name
        );
        assert!(
            census.transitions().iter().any(|transition| {
                transition
                    .label
                    .starts_with("merge_prepared/fast/self-satisfies/")
                    && matches!(
                        &transition.outcome,
                        TransitionOutcome::Refused { reason }
                            if reason.contains("as this publication's closure")
                    )
            }),
            "{}: the self-satisfies refusal names the closure the fold derives",
            member.name
        );
    }
    let prefix = &members[0];
    assert!(
        prefix
            .census
            .accepted_labels()
            .iter()
            .any(|label| label.starts_with("task_merged/") && names_a_repair(label)),
        "the prefix publishes a repair too"
    );
}

#[test]
fn no_seeded_census_has_a_dead_end_below_the_sequence_bound() {
    let bounds = CensusBounds::default();
    for member in family().iter().filter(|member| member.restricted) {
        let census = member.census;
        let mut at_the_bound = 0;
        for state in census.states() {
            if state.fold.finished().is_some()
                || state.trace.len() >= census.bounds().max_trace
                || census.has_legal_transition(state.id)
            {
                continue;
            }
            let next = state.fold.next_sequence().map_or(0, |sequence| sequence.0);
            assert!(
                next >= bounds.sequences,
                "{}: state {} is an unfinished dead end below the sequence bound (next \
                 sequence {next} of {}): {:?}",
                member.name,
                state.id,
                bounds.sequences,
                state
                    .trace
                    .iter()
                    .map(|event| event.body.kind())
                    .collect::<Vec<_>>()
            );
            assert!(
                state.fold.queue().is_some_and(|queue| !queue.is_empty()),
                "{}: state {}: a dead end at the sequence bound is a candidate the bound leaves \
                 queued",
                member.name,
                state.id
            );
            assert!(
                state.fold.transaction().is_none(),
                "{}: state {}: a dead end at the sequence bound holds no open \
                 transaction: {:?}",
                member.name,
                state.id,
                state
                    .fold
                    .transaction()
                    .map(|open| (open.candidate.key.0, open.sequence.0))
            );
            at_the_bound += 1;
        }
        assert!(
            at_the_bound > 0,
            "{}: the sequence bound stops at least one path with a candidate still queued, and \
             the census records that dead end rather than hiding it",
            member.name
        );
    }
}

fn open_verification(fold: &TopologyFold) -> Option<SequenceId> {
    fold.transaction()
        .filter(|open| matches!(open.class, TransactionClass::VerificationStarted { .. }))
        .map(|open| open.sequence)
}

fn unrecorded_state(fold: &TopologyFold) -> bool {
    !format!("{:?}", fold.state()).contains("charged: Some(")
}

fn applied(fold: &TopologyFold, events: &[TopologyEvent]) -> Option<TopologyFold> {
    let mut next = fold.clone();
    for event in events {
        let delta = next.plan_transition(event).ok()?;
        next.apply_delta(delta);
    }
    Some(next)
}

fn refusal_of(fold: &TopologyFold, event: &TopologyEvent) -> crate::topology::fold::FoldError {
    fold.plan_transition(event)
        .err()
        .unwrap_or_else(|| panic!("`{}` was admitted", event.body.kind()))
}

fn spend_already_recorded(error: &crate::topology::fold::FoldError, kind: &str) -> bool {
    matches!(error,
        crate::topology::fold::FoldError::InconsistentRecord { kind: refused, detail }
            if *refused == kind && detail.contains("already records the review passes"))
}

fn replayed_refusal(
    shape: PlanShape,
    trace: &[TopologyEvent],
    event: &TopologyEvent,
) -> crate::topology::fold::FoldError {
    let mut log = trace.to_vec();
    log.push(event.clone());
    TopologyFold::replay(inputs_for(shape), &log)
        .err()
        .unwrap_or_else(|| panic!("a log ending in `{}` replayed", event.body.kind()))
}

fn charged_with(sequence: u32, model: &str) -> TopologyEvent {
    let mut event = verification_charged(sequence, 1);
    if let TopologyEventBody::MergeVerificationCharged { data } = &mut event.body {
        for review in &mut data.reviews {
            review.model = model.to_owned();
        }
    }
    event
}

fn declined_sibling_of(fold: &TopologyFold) -> Option<Vec<TopologyEvent>> {
    use crate::topology::registry::{Lineage, Origin, repair_display_id};
    let open = fold.transaction()?;
    let root = open.candidate.key;
    let registry = fold.registry()?;
    let parent = registry.get(root)?.clone();
    if parent.lineage.is_some() {
        return None;
    }
    let key = TaskKey(u32::try_from(registry.len()).ok()?);
    let mut entry = parent.clone();
    entry.key = key;
    entry.display_id = crate::ir::TaskId::from(repair_display_id(1, &parent.display_id).as_str());
    entry.origin = Origin::MergeRepair;
    entry.deps = Vec::new();
    entry.display_deps = Vec::new();
    entry.lineage = Some(Lineage {
        root,
        parent: root,
        index: 1,
    });
    let binding = fold.rung_binding(root, 0)?;
    let question = crate::topology::events::FrozenQuestion {
        id: QuestionId::from("q-census-sibling"),
        key,
        kind: QuestionKind::Clarify,
        context: "the sibling asks which of two formats to keep".to_owned(),
        options: vec!["keep the first".to_owned()],
    };
    let mut record = attempt_record(1);
    record.failure = Some(crate::events::FailureRecord {
        kind: crate::ladder::FailureKind::NeedsHuman,
        origin: crate::ladder::FailureOrigin::Worker,
        reason: "the sibling asks which of two formats to keep".to_owned(),
        detail: None,
    });
    Some(vec![
        ev(TopologyEventBody::TaskSpawned {
            data: Box::new(crate::topology::events::TaskSpawned {
                spawn: crate::topology::events::FrozenSpawn {
                    key,
                    entry,
                    admission: crate::topology::events::SpawnAdmission::Runnable,
                },
            }),
        }),
        ev(TopologyEventBody::TaskDispatched {
            data: TaskDispatched {
                key,
                generation: GenerationId(0),
                base_sha: open.candidate.commit_sha.clone(),
                worktree_path: format!("/tmp/census/sibling-{}", key.0),
                lease: LeaseGrant::InheritedLineage { root },
                source_candidate: Some(open.candidate.clone()),
            },
        }),
        ev(TopologyEventBody::AttemptStarted {
            data: AttemptStarted4 {
                key,
                generation: GenerationId(0),
                attempt: AttemptNumber(1),
                rung: 0,
                binding,
                pool: None,
                resume_session: None,
                materialization_observed: Some(crate::topology::events::Materialization::Clean),
            },
        }),
        ev(TopologyEventBody::AttemptFinished {
            data: Box::new(AttemptFinished4 {
                key,
                generation: GenerationId(0),
                attempt: AttemptNumber(1),
                record: Box::new(record),
                settlement: AttemptSettlement::Closed {
                    transition: SettlementTransition::Parked {
                        question: question.clone(),
                    },
                    lease: LeaseDisposition::LineageHeld,
                },
            }),
        }),
        answer(
            key,
            &question.id,
            crate::topology::events::Answer4::Declined {
                decline_halts_run: false,
            },
        ),
    ])
}

struct Released {
    shape: PlanShape,
    trace: Vec<TopologyEvent>,
    fold: TopologyFold,
    sequence: SequenceId,
}

fn released_verifications() -> Vec<Released> {
    let mut out = Vec::new();
    for member in family() {
        for state in member.census.states() {
            let Some(sequence) = open_verification(&state.fold) else {
                continue;
            };
            if !unrecorded_state(&state.fold) {
                continue;
            }
            let Some(planted) = declined_sibling_of(&state.fold) else {
                continue;
            };
            let Some(fold) = applied(&state.fold, &planted) else {
                continue;
            };
            let mut trace = state.trace.clone();
            trace.extend(planted);
            out.push(Released {
                shape: member.shape,
                trace,
                fold,
                sequence,
            });
            if out.len() >= 256 {
                return out;
            }
        }
    }
    out
}

#[test]
fn a_charged_record_is_admitted_for_the_open_verification_and_moves_only_charged() {
    let mut admitted = 0_usize;
    for member in family() {
        for state in member.census.states() {
            let Some(sequence) = open_verification(&state.fold) else {
                continue;
            };
            if !unrecorded_state(&state.fold) {
                continue;
            }
            let before = format!("{:?}", state.fold.state());
            let after = applied(&state.fold, &[verification_charged(sequence.0, 1)])
                .unwrap_or_else(|| panic!("state {}: the record is admitted", state.id));
            assert_eq!(after.transaction(), state.fold.transaction());
            assert_eq!(after.queue(), state.fold.queue());
            assert_eq!(after.leases(), state.fold.leases());
            assert_eq!(after.pipeline_held(), state.fold.pipeline_held());
            assert_eq!(
                format!("{:?}", after.state()),
                before.replacen(
                    "charged: None",
                    &format!("charged: Some(SequenceId({}))", sequence.0),
                    1
                ),
                "state {}: the record moves `charged` and nothing else",
                state.id
            );
            admitted += 1;
        }
    }
    assert!(admitted > 100, "the sweep was not vacuous: {admitted}");
}

fn refused_for_the_failed_candidate(error: &crate::topology::fold::FoldError, kind: &str) -> bool {
    matches!(error,
        crate::topology::fold::FoldError::InconsistentRecord { kind: refused, detail }
            if *refused == kind
                && detail.contains("failed while integration sequence")
                && detail.contains("was verifying its candidate"))
}

fn opened_while(fold: &TopologyFold, start: &TopologyEvent, open: SequenceId) -> bool {
    matches!(fold.plan_transition(start),
        Err(crate::topology::fold::FoldError::TransactionAlreadyOpen { open: held, .. })
            if held == open.0)
}

#[test]
fn a_lineage_failure_keeps_its_verification_open_for_the_record_and_the_interrupted_terminal_and_refuses_the_carrying_ones_with_the_guard_error()
 {
    let mut covered: BTreeSet<&'static str> = BTreeSet::new();
    let mut cancelled_cases = 0_usize;
    for member in family() {
        for state in member.census.states() {
            let Some(sequence) = open_verification(&state.fold) else {
                continue;
            };
            if !unrecorded_state(&state.fold) {
                continue;
            }
            let Some(planted) = declined_sibling_of(&state.fold) else {
                continue;
            };
            let Some(cancelled) = applied(&state.fold, &planted) else {
                continue;
            };
            let open = cancelled
                .transaction()
                .unwrap_or_else(|| panic!("state {}: the decline keeps the transaction", state.id));
            assert_eq!(
                Some(open),
                state.fold.transaction(),
                "state {}: the cancelled verification's transaction is the one it started",
                state.id
            );
            assert_eq!(
                cancelled.task_state(open.candidate.key),
                Some(TaskState::Failed),
                "state {}: the candidate's task failed with its lineage",
                state.id
            );
            let start = verification_started(
                sequence.0 + 1,
                open.candidate.key,
                open.candidate.generation.0,
                "pins/later",
                open.candidate.commit_sha.clone(),
                open.candidate.commit_sha.clone(),
            );
            assert!(
                opened_while(&cancelled, &start, sequence),
                "state {}: a later start is refused while the cancelled verification is open",
                state.id
            );

            let record = verification_charged(sequence.0, 1);
            let recorded =
                applied(&cancelled, std::slice::from_ref(&record)).unwrap_or_else(|| {
                    panic!(
                        "state {}: the record is admitted for the open transaction",
                        state.id
                    )
                });
            let mut trace = state.trace.clone();
            trace.extend(planted);
            trace.push(record);
            assert!(
                opened_while(&recorded, &start, sequence),
                "state {}",
                state.id
            );

            for candidate in classes(&state.fold) {
                let carrying = match &candidate.event.body {
                    TopologyEventBody::MergeVerificationUnavailable { data } => {
                        data.sequence == sequence
                    }
                    TopologyEventBody::MergePrepared { data } => {
                        data.sequence == sequence && data.disposition != PreparedDisposition::Fast
                    }
                    TopologyEventBody::MergeRejected { data } => {
                        data.sequence == sequence
                            && matches!(
                                data.disposition,
                                crate::topology::events::RejectionDisposition::CodeRejected { .. }
                            )
                    }
                    _ => false,
                };
                if !carrying || state.fold.plan_transition(&candidate.event).is_err() {
                    continue;
                }
                let kind = candidate.event.body.kind();
                for (when, fold) in [("before the record", &cancelled), ("after it", &recorded)] {
                    let live = refusal_of(fold, &candidate.event);
                    assert!(
                        refused_for_the_failed_candidate(&live, kind),
                        "state {}: `{}` {when}: {live}",
                        state.id,
                        candidate.label
                    );
                }
                assert_eq!(
                    replayed_refusal(member.shape, &trace, &candidate.event),
                    refusal_of(&recorded, &candidate.event)
                );
                covered.insert(kind);
            }

            let settled = ev(TopologyEventBody::MergeVerificationInterrupted {
                data: crate::topology::events::MergeVerificationInterrupted {
                    sequence,
                    detail: "the census settles the cancelled verification".to_owned(),
                },
            });
            let ended = applied(&recorded, std::slice::from_ref(&settled)).unwrap_or_else(|| {
                panic!(
                    "state {}: the interrupted terminal is admitted after the record",
                    state.id
                )
            });
            assert_eq!(ended.transaction(), None, "state {}", state.id);
            assert!(
                !opened_while(&ended, &start, sequence),
                "state {}: the terminal closed the transaction",
                state.id
            );
            cancelled_cases += 1;
        }
    }
    assert!(
        cancelled_cases > 0,
        "a declined lineage sibling cancelled an explored verification"
    );
    assert_eq!(
        covered.into_iter().collect::<Vec<_>>(),
        vec![
            "merge_prepared",
            "merge_rejected",
            "merge_verification_unavailable"
        ]
    );
}

#[test]
fn a_charged_record_is_refused_with_no_pass_after_its_terminal_and_for_an_authorized_publication() {
    let mut refused: BTreeSet<&'static str> = BTreeSet::new();
    for member in family() {
        for state in member.census.states() {
            if !unrecorded_state(&state.fold) {
                continue;
            }
            let last = state.trace.last().map(|event| &event.body);
            match last {
                Some(
                    TopologyEventBody::MergeRejected { .. }
                    | TopologyEventBody::MergeVerificationUnavailable { .. }
                    | TopologyEventBody::MergeVerificationInterrupted { .. },
                ) if state.fold.transaction().is_none() => {
                    let sequence = last.and_then(TopologyEventBody::sequence).expect("seq");
                    let error = refusal_of(&state.fold, &verification_charged(sequence.0, 1));
                    assert!(
                        matches!(
                            error,
                            crate::topology::fold::FoldError::WrongSequence { .. }
                        ),
                        "state {}: {error}",
                        state.id
                    );
                    refused.insert(last.map_or("", TopologyEventBody::kind));
                }
                _ => {}
            }
            if let Some(open) = state.fold.transaction() {
                if matches!(open.class, TransactionClass::Prepared { .. }) {
                    let error = refusal_of(&state.fold, &verification_charged(open.sequence.0, 1));
                    assert!(
                        matches!(&error,
                            crate::topology::fold::FoldError::InconsistentRecord { detail, .. }
                                if detail.contains("already authorized to publish")),
                        "state {}: {error}",
                        state.id
                    );
                    refused.insert("prepared");
                }
            }
            if let Some(sequence) = open_verification(&state.fold) {
                let error = refusal_of(&state.fold, &verification_charged(sequence.0, 0));
                assert!(
                    matches!(&error,
                        crate::topology::fold::FoldError::InconsistentRecord { detail, .. }
                            if detail.contains("records no review pass")),
                    "state {}: {error}",
                    state.id
                );
                refused.insert("empty");
            }
        }
    }
    assert_eq!(
        refused.into_iter().collect::<Vec<_>>(),
        vec![
            "empty",
            "merge_rejected",
            "merge_verification_interrupted",
            "merge_verification_unavailable",
            "prepared"
        ]
    );
}

#[test]
fn a_second_charged_record_for_a_sequence_is_refused_live_and_on_replay() {
    let mut cases = BTreeSet::new();
    for member in family() {
        for state in member.census.states() {
            let Some(sequence) = open_verification(&state.fold) else {
                continue;
            };
            if !unrecorded_state(&state.fold) || cases.len() >= 2 {
                continue;
            }
            let first = verification_charged(sequence.0, 1);
            let resume = run_resumed(run_started_unauthenticated().runner);
            for (case, prefix) in [
                ("open", vec![first.clone()]),
                ("resumed", vec![first.clone(), resume]),
            ] {
                let Some(fold) = applied(&state.fold, &prefix) else {
                    continue;
                };
                let mut trace = state.trace.clone();
                trace.extend(prefix);
                for second in [first.clone(), charged_with(sequence.0, "disjoint-model")] {
                    let live = refusal_of(&fold, &second);
                    assert!(
                        spend_already_recorded(&live, "merge_verification_charged"),
                        "{case}: {live}"
                    );
                    assert_eq!(replayed_refusal(member.shape, &trace, &second), live);
                }
                cases.insert(case);
            }
        }
    }
    for case in released_verifications().iter().take(1) {
        let first = verification_charged(case.sequence.0, 1);
        let fold =
            applied(&case.fold, std::slice::from_ref(&first)).expect("the first is admitted");
        let mut trace = case.trace.clone();
        trace.push(first.clone());
        for second in [
            first.clone(),
            charged_with(case.sequence.0, "disjoint-model"),
        ] {
            let live = refusal_of(&fold, &second);
            assert!(
                spend_already_recorded(&live, "merge_verification_charged"),
                "cancelled: {live}"
            );
            assert_eq!(replayed_refusal(case.shape, &trace, &second), live);
        }
        cases.insert("cancelled");
    }
    assert_eq!(
        cases.into_iter().collect::<Vec<_>>(),
        vec!["cancelled", "open", "resumed"]
    );
}

#[test]
fn a_carrying_terminal_after_a_charged_record_is_refused_and_the_interrupted_one_admitted() {
    let mut covered: BTreeSet<&'static str> = BTreeSet::new();
    let mut interrupted = 0_usize;
    for member in family() {
        for state in member.census.states() {
            let Some(sequence) = open_verification(&state.fold) else {
                continue;
            };
            if !unrecorded_state(&state.fold) {
                continue;
            }
            let record = verification_charged(sequence.0, 1);
            let after = applied(&state.fold, std::slice::from_ref(&record)).expect("admitted");
            let mut trace = state.trace.clone();
            trace.push(record);
            for candidate in classes(&state.fold) {
                let carrying = match &candidate.event.body {
                    TopologyEventBody::MergeVerificationUnavailable { data } => {
                        data.sequence == sequence
                    }
                    TopologyEventBody::MergePrepared { data } => {
                        data.sequence == sequence && data.disposition != PreparedDisposition::Fast
                    }
                    TopologyEventBody::MergeRejected { data } => {
                        data.sequence == sequence
                            && matches!(
                                data.disposition,
                                crate::topology::events::RejectionDisposition::CodeRejected { .. }
                            )
                    }
                    _ => false,
                };
                if !carrying || state.fold.plan_transition(&candidate.event).is_err() {
                    continue;
                }
                let kind = candidate.event.body.kind();
                let live = refusal_of(&after, &candidate.event);
                assert!(
                    spend_already_recorded(&live, kind),
                    "`{}`: {live}",
                    candidate.label
                );
                assert_eq!(
                    replayed_refusal(member.shape, &trace, &candidate.event),
                    live
                );
                covered.insert(kind);
            }
            let settled = ev(TopologyEventBody::MergeVerificationInterrupted {
                data: crate::topology::events::MergeVerificationInterrupted {
                    sequence,
                    detail: "the census killed the verifier".to_owned(),
                },
            });
            after
                .plan_transition(&settled)
                .expect("the interrupted terminal, which carries no cost, is admitted");
            interrupted += 1;
        }
    }
    assert_eq!(
        covered.into_iter().collect::<Vec<_>>(),
        vec![
            "merge_prepared",
            "merge_rejected",
            "merge_verification_unavailable"
        ]
    );
    assert!(interrupted > 100, "{interrupted}");
}

/// Every attempt running in `fold` whose spend no `attempt_charged` has recorded: its task,
/// generation and number.
fn uncharged_attempts(fold: &TopologyFold) -> Vec<(TaskKey, GenerationId, AttemptNumber)> {
    let mut running = Vec::new();
    for key in every_key(fold) {
        for held in fold.task(key).map_or(&[][..], |task| &task.generations) {
            if let GenerationClass::InFlight { attempt } = held.class {
                if held.spend_recorded != Some(attempt) {
                    running.push((key, held.id, attempt));
                }
            }
        }
    }
    running
}

fn counts_the_attempt_twice(detail: &str) -> bool {
    detail.contains("an `attempt_charged` already records") && detail.contains("count it twice")
}

fn attempt_spend_already_recorded(error: &FoldError, kind: &str) -> bool {
    matches!(error,
        FoldError::InconsistentRecord { kind: refused, detail }
            if *refused == kind && counts_the_attempt_twice(detail))
}

#[test]
fn an_attempt_charge_is_admitted_for_every_running_attempt_and_moves_only_its_record() {
    let mut admitted = 0_usize;
    for member in family() {
        let mut here = 0_usize;
        for state in member.census.states() {
            for (key, generation, attempt) in uncharged_attempts(&state.fold) {
                let charge = attempt_charged(key, generation.0, attempt, Some(0.25));
                let after =
                    applied(&state.fold, std::slice::from_ref(&charge)).unwrap_or_else(|| {
                        panic!(
                            "{}: state {}: the charge for {} g{} a{} is admitted",
                            member.name,
                            state.id,
                            label(key),
                            generation.0,
                            attempt.0
                        )
                    });
                let before: Vec<_> = every_key(&state.fold)
                    .into_iter()
                    .filter_map(|other| state.fold.task(other).cloned())
                    .collect();
                let mut expected = before.clone();
                expected
                    .get_mut(key.index())
                    .and_then(|task| {
                        task.generations
                            .iter_mut()
                            .find(|held| held.id == generation)
                    })
                    .expect("the running attempt has a generation")
                    .spend_recorded = Some(attempt);
                assert_eq!(
                    format!("{:?}", after.state()),
                    format!("{:?}", state.fold.state()).replacen(
                        &format!("tasks: {before:?}"),
                        &format!("tasks: {expected:?}"),
                        1
                    ),
                    "{}: state {}: the charge for {} moves `spend_recorded` of its generation \
                     and nothing else",
                    member.name,
                    state.id,
                    label(key)
                );
                here += 1;
            }
        }
        assert!(here > 0, "{}: no attempt was charged", member.name);
        admitted += here;
    }
    assert!(admitted > 1_000, "the sweep was not vacuous: {admitted}");
}

#[test]
fn a_carrying_settlement_or_a_second_charge_after_an_attempt_charge_is_refused_and_the_interruption_admitted()
 {
    let mut covered: BTreeSet<(&'static str, &'static str)> = BTreeSet::new();
    let mut charged = 0_usize;
    let mut interrupted = 0_usize;
    for member in family() {
        let mut here = 0_usize;
        for state in member.census.states() {
            let running = uncharged_attempts(&state.fold);
            if running.is_empty() {
                continue;
            }
            let offered = classes(&state.fold);
            for (key, generation, attempt) in running {
                let mut carrying = Vec::new();
                let mut interruptions = Vec::new();
                for candidate in &offered {
                    let (settles, of) = match &candidate.event.body {
                        TopologyEventBody::AttemptFinished { data } => {
                            (false, (data.key, data.generation, data.attempt))
                        }
                        TopologyEventBody::CandidatePrepared { data } => (
                            false,
                            (
                                data.key,
                                data.generation,
                                AttemptNumber(data.attempt.attempt),
                            ),
                        ),
                        TopologyEventBody::AttemptCharged { data } => {
                            (false, (data.key, data.generation, data.attempt))
                        }
                        TopologyEventBody::AttemptInterrupted { data } => {
                            (true, (data.key, data.generation, data.attempt))
                        }
                        _ => continue,
                    };
                    if of != (key, generation, attempt) {
                        continue;
                    }
                    if settles {
                        interruptions.push(candidate);
                    } else if state.fold.plan_transition(&candidate.event).is_ok() {
                        carrying.push(candidate);
                    }
                }

                let charge = attempt_charged(key, generation.0, attempt, Some(0.25));
                let resume = run_resumed(run_started_unauthenticated().runner);
                for (case, prefix) in [
                    ("open", vec![charge.clone()]),
                    ("resumed", vec![charge, resume]),
                ] {
                    let at = format!("{}: state {} {case}", member.name, state.id);
                    let fold = applied(&state.fold, &prefix)
                        .unwrap_or_else(|| panic!("{at}: the charge and the resume are admitted"));
                    let mut trace = state.trace.clone();
                    trace.extend(prefix);
                    // Replayed once for all the offers: each is then refused by a fold that
                    // read the whole log, as it is when the log ends in the offer.
                    let replayed = TopologyFold::replay(inputs_for(member.shape), &trace)
                        .unwrap_or_else(|error| panic!("{at}: the log replays: {error}"));
                    for candidate in &carrying {
                        let kind = candidate.event.body.kind();
                        let live = refusal_of(&fold, &candidate.event);
                        assert!(
                            attempt_spend_already_recorded(&live, kind),
                            "{at}: `{}`: {live}",
                            candidate.label
                        );
                        assert_eq!(
                            refusal_of(&replayed, &candidate.event),
                            live,
                            "{at}: `{}` on replay",
                            candidate.label
                        );
                        covered.insert((case, kind));
                    }
                    for candidate in &interruptions {
                        for (how, fold) in [("live", &fold), ("on replay", &replayed)] {
                            if let Err(error) = fold.plan_transition(&candidate.event) {
                                panic!("{at}: `{}` {how}: {error}", candidate.label);
                            }
                        }
                        interrupted += 1;
                    }
                }
                here += 1;
            }
        }
        assert!(here > 0, "{}: no attempt was charged", member.name);
        charged += here;
    }
    assert!(charged > 1_000, "the sweep was not vacuous: {charged}");
    assert_eq!(
        interrupted,
        2 * charged,
        "each charged attempt is offered one interruption, before a resume and after it"
    );
    assert_eq!(
        covered.into_iter().collect::<Vec<_>>(),
        vec![
            ("open", "attempt_charged"),
            ("open", "attempt_finished"),
            ("open", "candidate_prepared"),
            ("resumed", "attempt_charged"),
            ("resumed", "attempt_finished"),
            ("resumed", "candidate_prepared"),
        ]
    );
}

#[test]
fn the_census_refuses_every_empty_charge_and_takes_a_priced_one_once() {
    let (mut empty, mut taken, mut truncated, mut again) = (0_usize, 0_usize, 0_usize, 0_usize);
    for member in family() {
        let name = member.name;
        let census = member.census;
        for transition in census.transitions() {
            let label = &*transition.label;
            let from = transition.from;
            if label.starts_with("attempt_charged/empty/") {
                assert!(
                    matches!(&transition.outcome,
                        TransitionOutcome::Refused { reason }
                            if reason.contains("a charge with nothing in it")),
                    "{name}: state {from}: `{label}`: {:?}",
                    transition.outcome
                );
                empty += 1;
            }
            if !label.starts_with("attempt_charged/priced/") {
                continue;
            }
            match &transition.outcome {
                TransitionOutcome::Accepted { to } => {
                    let repeats: Vec<_> = census
                        .outgoing(*to)
                        .filter(|next| &*next.label == label)
                        .collect();
                    assert!(
                        matches!(repeats.as_slice(),
                            [repeat] if matches!(&repeat.outcome,
                                TransitionOutcome::Refused { reason }
                                    if counts_the_attempt_twice(reason))),
                        "{name}: state {to}, reached through `{label}`, offers it once more and \
                         refuses it: {repeats:?}"
                    );
                    taken += 1;
                }
                // The fold took the charge, and the ceiling on states kept what it led to out.
                TransitionOutcome::Truncated => truncated += 1,
                TransitionOutcome::Refused { reason } => {
                    assert!(
                        counts_the_attempt_twice(reason),
                        "{name}: state {from}: `{label}`: {reason}"
                    );
                    assert!(
                        census.states()[from]
                            .trace
                            .iter()
                            .any(|event| event.body.kind() == "attempt_charged"),
                        "{name}: state {from} refused `{label}` with no charge in its log"
                    );
                    again += 1;
                }
            }
        }
    }
    assert!(
        taken > 100 && again > 100,
        "the sweep was not vacuous: taken {taken}, refused again {again}"
    );
    assert_eq!(
        empty,
        taken + truncated + again,
        "every running attempt is offered an empty charge and a priced one"
    );
}

fn census_mount(target: &str, read_only: bool, object: u64) -> RecordedMount {
    RecordedMount {
        source: format!("/srv/census{target}"),
        target: target.to_owned(),
        read_only,
        source_identity: MountSourceIdentity::Unix {
            kind: MountSourceKind::Directory,
            device: 64_769,
            inode: object,
        },
    }
}

#[test]
fn a_run_resumed_whose_mounts_moved_is_refused_by_the_existing_runner_equality() {
    let mut mounted = run_started();
    mounted.runner.mounts = vec![
        census_mount("/cache", true, 11),
        census_mount("/tools", false, 12),
    ];
    let mut fold = TopologyFold::new(inputs());
    let delta = fold
        .plan_transition(&ev(TopologyEventBody::RunStarted {
            data: Box::new(mounted.clone()),
        }))
        .expect("a run that recorded mounts starts");
    fold.apply_delta(delta);
    fold.plan_transition(&run_resumed(mounted.runner.clone()))
        .expect("a resume that re-established the recorded mounts is admitted");

    type Mover = fn(&mut RunnerPolicy);
    let movers: [(&str, Mover); 5] = [
        ("dropped", |runner| runner.mounts.clear()),
        ("a source rebound", |runner| {
            runner.mounts[0] = census_mount("/cache", true, 21);
        }),
        ("read-write now", |runner| {
            runner.mounts[0].read_only = false
        }),
        ("a target moved", |runner| {
            runner.mounts[1] = census_mount("/toolchain", false, 12);
        }),
        ("one more", |runner| {
            runner.mounts.push(census_mount("/zeta", true, 13));
        }),
    ];
    for (name, moved) in movers {
        let mut runner = mounted.runner.clone();
        moved(&mut runner);
        match fold.plan_transition(&run_resumed(runner)) {
            Err(FoldError::RunnerMoved { field }) => assert_eq!(
                field, "configured mount set",
                "a resume whose mounts were {name} was refused naming another field"
            ),
            Err(other) => panic!("a resume whose mounts were {name} was refused as {other}"),
            Ok(_) => panic!("a resume whose mounts were {name} was admitted"),
        }
    }

    let plain = started();
    match plain.plan_transition(&run_resumed(mounted.runner)) {
        Err(FoldError::RunnerMoved { field }) => assert_eq!(field, "configured mount set"),
        Err(other) => panic!("a resume that added mounts was refused as {other}"),
        Ok(_) => panic!("a resume that added mounts to a run without them was admitted"),
    }
}

#[test]
fn the_report_projects_the_recorded_mounts_and_an_unmounted_record_projects_as_before() {
    use crate::engine::topology::report::TopologyReport;

    let mut mounted = run_started();
    mounted.runner.mounts = vec![
        census_mount("/cache", true, 11),
        census_mount("/tools", false, 12),
    ];
    for started in [run_started(), mounted] {
        let has_mounts = !started.runner.mounts.is_empty();
        let events = vec![ev(TopologyEventBody::RunStarted {
            data: Box::new(started.clone()),
        })];
        let fold = TopologyFold::replay(inputs(), &events).expect("the record replays");
        let report = TopologyReport::derive(RUN_ID, &fold, &events).expect("the report derives");
        assert_eq!(
            report.runner, started.runner,
            "report.json's runner is the recorded one"
        );
        assert_eq!(
            report.compute_digest().expect("digests"),
            report.digest,
            "the digest covers the projected runner"
        );
        let value = serde_json::to_value(&report).expect("serializes");
        let runner = value["runner"].as_object().expect("an object");
        let rendered = report.render();
        if has_mounts {
            assert_eq!(
                runner.get("mounts"),
                Some(&serde_json::to_value(&started.runner.mounts).expect("serializes")),
                "report.json does not carry the recorded mounts"
            );
            for line in [
                "runner mounts: 2",
                "  /cache <- /srv/census/cache (read-only, directory device 64769 inode 11)",
                "  /tools <- /srv/census/tools (read-write, directory device 64769 inode 12)",
            ] {
                assert!(
                    rendered.contains(line),
                    "the rendering does not say `{line}`:\n{rendered}"
                );
            }
            let mut unmounted = value.clone();
            unmounted["runner"]
                .as_object_mut()
                .expect("an object")
                .remove("mounts")
                .expect("present");
            assert!(
                !report.is_fresh_against(&serde_json::to_vec(&unmounted).expect("serializes")),
                "a report.json that lost the recorded mounts reads as fresh"
            );
        } else {
            assert_eq!(
                runner.keys().map(String::as_str).collect::<Vec<_>>(),
                vec!["credential_volumes", "image", "kind", "policy"],
                "an unmounted record projects exactly the fields it always did"
            );
            assert!(!rendered.contains("runner mounts"), "{rendered}");
        }
        assert!(
            report.is_fresh_against(&serde_json::to_vec_pretty(&report).expect("serializes")),
            "the stored report does not read back as fresh"
        );
    }

    let mut windows = run_started();
    windows.runner.mounts = vec![RecordedMount {
        source: r"C:\srv\census".to_owned(),
        target: "/census".to_owned(),
        read_only: false,
        source_identity: MountSourceIdentity::Windows {
            kind: MountSourceKind::File,
            volume_serial: 0x1234,
            file_id: "00112233445566778899aabbccddeeff".to_owned(),
        },
    }];
    let events = vec![ev(TopologyEventBody::RunStarted {
        data: Box::new(windows.clone()),
    })];
    let fold = TopologyFold::replay(inputs(), &events).expect("the record replays");
    let report = TopologyReport::derive(RUN_ID, &fold, &events).expect("the report derives");
    assert_eq!(report.runner, windows.runner);
    let rendered = report.render();
    assert!(
        rendered.contains(
            "  /census <- C:\\srv\\census (read-write, file volume 0x0000000000001234 file \
             00112233445566778899aabbccddeeff)"
        ),
        "{rendered}"
    );
}

#[test]
fn every_seeded_census_accepts_one_amendment_and_refuses_its_repeat() {
    for member in family().iter().filter(|member| member.restricted) {
        let name = member.name;
        let census = member.census;
        let amended: Vec<bool> = census
            .states()
            .iter()
            .map(|state| {
                state.trace.iter().any(|event| {
                    matches!(
                        &event.body,
                        TopologyEventBody::PlanAmended { data }
                            if data.amendment.0 == BODY_AMENDMENT
                    )
                })
            })
            .collect();
        let mut landed: BTreeSet<usize> = BTreeSet::new();
        for transition in census.transitions() {
            let label = &*transition.label;
            let TransitionOutcome::Accepted { to } = transition.outcome else {
                continue;
            };
            if !label.starts_with("plan_amended/edit-body/") {
                continue;
            }
            let from = transition.from;
            assert!(
                !amended[from] && amended[to],
                "{name}: state {from} accepted `{label}` into state {to}, and an edit is \
                 accepted only before its id is applied"
            );
            landed.insert(to);
        }
        assert!(
            !landed.is_empty(),
            "{name}: the edit offer is accepted in some state"
        );
        for to in landed {
            let fold = &census.states()[to].fold;
            let mut repeats = 0;
            for transition in census.outgoing(to) {
                let label = &*transition.label;
                if !label.starts_with("plan_amended/edit-body/") {
                    continue;
                }
                let TransitionOutcome::Refused { reason } = &transition.outcome else {
                    panic!("{name}: state {to} accepted `{label}` again");
                };
                let offer = amended_body_offer(fold).expect("the edit is offered");
                assert_eq!(
                    offer.label, label,
                    "{name}: state {to}: the refusal is of the generator's own edit"
                );
                let error = refusal_of(fold, &offer.event);
                assert!(
                    matches!(
                        &error,
                        FoldError::AmendmentRefused {
                            amendment,
                            refusal: AmendmentRefusal::AlreadyApplied,
                        } if amendment == BODY_AMENDMENT
                    ),
                    "{name}: state {to} refused `{label}` for another reason: {error}"
                );
                assert_eq!(
                    &**reason,
                    error.to_string(),
                    "{name}: state {to}: the census records the fold's own refusal"
                );
                repeats += 1;
            }
            assert!(
                repeats > 0,
                "{name}: state {to}, reached through an accepted edit, offers the edit again"
            );
        }
    }
}

#[test]
fn an_amended_run_explores_under_the_full_generator() {
    let spec_of = |fold: &TopologyFold| {
        fold.registry()
            .and_then(|registry| registry.get(ALEPH))
            .map(|entry| entry.spec.clone())
    };
    let mut start = started();
    let mut edited = spec_of(&start).expect("aleph is registered");
    edited.title = format!("{}, amended", edited.title);
    edited.body = AMENDED_BODY.to_owned();
    edited.acceptance = vec!["aleph's amended acceptance holds".to_owned()];
    let amendment = plan_amended(
        BODY_AMENDMENT,
        vec![crate::topology::events::AmendOp::EditSpec {
            key: ALEPH,
            title: edited.title.clone(),
            body: edited.body.clone(),
            acceptance: edited.acceptance.clone(),
            path_hints: edited.path_hints.clone(),
        }],
    );
    let mut seed = vec![run_started_event()];
    apply_seed_event(&mut start, &mut seed, amendment.clone());
    assert_eq!(
        spec_of(&start).as_ref(),
        Some(&edited),
        "the seed holds aleph's edited text"
    );
    let census = Census::explore(
        start,
        seed,
        CensusBounds {
            max_states: 3_000,
            ..CensusBounds::default()
        },
        classes,
    );
    assert_eq!(
        census.states()[0].trace,
        [run_started_event(), amendment],
        "the amended run's trace is its start and the edit"
    );
    assert!(
        census.states().len() > 1,
        "the amended run explores past its seed"
    );
    for state in census.states() {
        let id = state.id;
        let replayed = TopologyFold::replay(inputs(), &state.trace)
            .unwrap_or_else(|error| panic!("state {id} does not replay: {error}"));
        assert!(
            replayed.state() == state.fold.state(),
            "state {id} replays to a different state"
        );
        assert_eq!(
            spec_of(&state.fold).as_ref(),
            Some(&edited),
            "state {id} no longer holds aleph's edited text"
        );
    }
}
