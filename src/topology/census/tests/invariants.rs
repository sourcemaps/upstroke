use super::*;

#[test]
fn the_publication_relations_are_exercised_in_both_directions() {
    let members = family();
    let accepted: BTreeSet<&str> = members
        .iter()
        .flat_map(|member| member.census.accepted_labels())
        .collect();
    let refused: BTreeSet<&str> = members
        .iter()
        .flat_map(|member| member.census.refused_labels())
        .collect();

    for matching in [
        "merge_prepared/fast/match/aleph/g0",
        "merge_prepared/stale_clean/match/aleph/g0",
        "merge_prepared/already_present/match/aleph/g0",
    ] {
        assert!(
            accepted.contains(matching),
            "`{matching}` was never accepted: {:?}",
            accepted
                .iter()
                .filter(|label| label.starts_with("merge_prepared/"))
                .collect::<Vec<_>>()
        );
    }
    for mismatching in [
        "merge_prepared/fast/moved-head/aleph/g0",
        "merge_prepared/fast/other-proposed/aleph/g0",
        "merge_prepared/fast/with-pin/aleph/g0",
        "merge_prepared/fast/with-verification/aleph/g0",
        "merge_prepared/stale_clean/mismatch/aleph/g0",
        "merge_prepared/already_present/mismatch/aleph/g0",
    ] {
        assert!(
            refused.contains(mismatching),
            "`{mismatching}` was never refused"
        );
        assert!(
            !accepted.contains(mismatching),
            "`{mismatching}` was accepted somewhere, and it names a relation the fold must refuse"
        );
    }
    assert!(members.iter().any(|member| {
        member.census.transitions().iter().any(|transition| {
            &*transition.label == "merge_prepared/fast/with-pin/aleph/g0"
                && matches!(transition.outcome, TransitionOutcome::Refused { .. })
        })
    }));
}

#[test]
fn no_offer_is_unmapped_and_every_class_is_offered_everywhere() {
    for member in family() {
        let census = member.census;
        if !member.restricted {
            let at_root = classes(&started()).len();
            assert!(at_root > 100, "{at_root} classes is a thin census");
        }
        let offered: usize = census
            .states()
            .iter()
            .filter(|state| state.trace.len() < census.bounds().max_trace)
            .map(|state| (member.classes)(&state.fold).len())
            .sum();
        assert_eq!(
            census.transitions().len(),
            offered,
            "an offer produced neither an acceptance, a refusal nor a truncation"
        );
        let mut truncated = 0usize;
        for transition in census.transitions() {
            match &transition.outcome {
                TransitionOutcome::Accepted { to } => assert!(*to < census.states().len()),
                TransitionOutcome::Refused { reason } => {
                    assert!(!reason.is_empty(), "{}", transition.label);
                }
                TransitionOutcome::Truncated => truncated += 1,
            }
        }
        assert!(!census.accepted_labels().is_empty());
        assert!(!census.refused_labels().is_empty());
        assert_eq!(
            census.truncated(),
            truncated > 0,
            "a truncated offer is what the census reports as its truncation, and nothing else is"
        );
        if member.restricted {
            assert!(
                !census.truncated() && truncated == 0,
                "{}: a seeded census closes, and closing is no truncated offer at all",
                member.name
            );
            continue;
        }
        assert!(
            census.truncated(),
            "the bounded space is larger than the state ceiling; a prefix that closed under it \
         would mean the generator lost its classes"
        );
        assert_eq!(
            census.states().len(),
            census.bounds().max_states,
            "the prefix explored exactly to its state ceiling"
        );
    }
}

#[test]
fn replaying_every_explored_trace_reaches_the_state_it_was_explored_at() {
    for member in family() {
        let census = member.census;
        for state in census.states() {
            let replayed = TopologyFold::replay(inputs_for(member.shape), &state.trace)
                .unwrap_or_else(|error| panic!("state {} does not replay: {error}", state.id));
            assert!(
                replayed.state() == state.fold.state(),
                "state {} replays to a different state",
                state.id
            );
            assert_eq!(
                replayed.derived_outcome(),
                state.outcome,
                "state {} classifies differently live and on replay",
                state.id
            );
            let again = TopologyFold::replay(inputs_for(member.shape), &state.trace)
                .expect("replays again");
            assert!(again.state() == replayed.state(), "state {}", state.id);
        }
    }
}

#[test]
fn the_census_reaches_every_outcome_and_says_what_it_did_not_reach() {
    let members = family();
    let union: Vec<&CensusState> = members
        .iter()
        .flat_map(|member| member.census.states().iter())
        .collect();
    let reached: BTreeSet<String> = union
        .iter()
        .filter_map(|state| match &state.outcome {
            DerivedOutcome::Ending(outcome) => Some(format!("{outcome:?}")),
            _ => None,
        })
        .collect();
    for outcome in ["Complete", "Halted", "BudgetExceeded", "Parked"] {
        assert!(
            reached.contains(outcome),
            "{outcome} unreached: {reached:?}"
        );
    }
    let mut compared = 0;
    for state in &union {
        if state.fold.finished().is_some() {
            for outcome in [
                RunOutcome::Complete,
                RunOutcome::Parked,
                RunOutcome::Halted,
                RunOutcome::BudgetExceeded,
            ] {
                let event = run_finished(&state.fold, outcome.clone());
                assert!(
                    state.fold.plan_transition(&event).is_err(),
                    "state {}: a run ends once",
                    state.id
                );
            }
            continue;
        }
        for outcome in [
            RunOutcome::Complete,
            RunOutcome::Parked,
            RunOutcome::Halted,
            RunOutcome::BudgetExceeded,
        ] {
            let event = run_finished(&state.fold, outcome.clone());
            let accepted = state.fold.plan_transition(&event).is_ok();
            assert_eq!(
                accepted,
                state.outcome == DerivedOutcome::Ending(outcome.clone()),
                "state {}: run_finished({outcome:?}) against {:?}",
                state.id,
                state.outcome
            );
            compared += 1;
        }
    }
    assert!(compared > 100, "only {compared} guards were compared");
}

#[test]
fn the_census_runs_at_the_packets_bounds_and_says_where_it_stopped() {
    let bounds = CensusBounds::default();
    assert_eq!(bounds.originals, 3);
    assert_eq!(bounds.repairs, 2);
    assert_eq!(bounds.generations_per_task, 2);
    assert_eq!(bounds.attempts_per_generation, 2);
    assert_eq!(bounds.sequences, 4);
    assert_eq!(bounds.lineages, 2);
    assert_eq!(
        bounds.defers + 1,
        run_started().limits.max_defers,
        "verification defers per candidate are bounded by the fixture's max_defers, whose \
         last outage parks rather than defers"
    );
    assert_eq!(bounds.defers, 1);
    assert_eq!(bounds.questions, 2);
    assert_eq!(bounds.review_passes, 1);
    assert_eq!(bounds.resumes, 2);
    assert_eq!(bounds.max_states, 20_000);

    let census = census();
    let in_flight = census
        .states()
        .iter()
        .find(|state| !state.fold.pipeline_reservable() && state.fold.finished().is_none())
        .expect("an unfinished state holds the pipeline");
    assert!(
        classes(&in_flight.fold)
            .iter()
            .any(|candidate| candidate.label == "budget_exceeded"),
        "state {}: `budget_exceeded` is offered at any state of a run that is not over, the \
         pipeline held or not",
        in_flight.id
    );
    let registry = started().registry().expect("started").len();
    assert_eq!(
        registry, 3,
        "the fixture plan is the bound's three originals"
    );
    assert_eq!(MAIN_SHAPE, PlanShape::FanOut);
    assert_eq!(
        started().registry().expect("started").entries()[2].deps,
        vec![ALEPH],
        "gimel fans out from aleph"
    );
    assert!(
        census
            .accepted_labels()
            .iter()
            .any(|label| label.starts_with("merge_rejected/")),
        "the census registers repairs through rejections"
    );
    assert!(
        census
            .accepted_labels()
            .iter()
            .any(|label| label.starts_with("task_dispatched/r3")),
        "and dispatches one"
    );
    assert!(
        census.states().iter().any(|state| {
            state
                .fold
                .leases()
                .is_some_and(|leases| !leases.lineages().is_empty())
        }),
        "a lineage lease is held somewhere in the explored set"
    );
    assert!(
        census.truncated() && census.states().len() == bounds.max_states,
        "the space under these bounds does not close under the state ceiling, and the \
         census says so rather than reading as complete"
    );
}

#[test]
fn the_fixture_varies_every_field_a_relation_reads() {
    let started = run_started();
    let limits = BTreeSet::from([
        started.limits.max_parallel,
        started.limits.max_defers,
        started.limits.max_merge_repairs,
    ]);
    assert_eq!(limits.len(), 3, "a fold reading one limit for another");
    let efforts = BTreeSet::from([
        format!("{:?}", started.effort_policy.small),
        format!("{:?}", started.effort_policy.mid),
        format!("{:?}", started.effort_policy.frontier),
        format!("{:?}", started.effort_policy.review),
    ]);
    assert_eq!(efforts.len(), 4);
    assert_ne!(started.chains[0].tiers.len(), started.chains[1].tiers.len());
    assert_ne!(
        started.chains[0].attempts_per,
        started.chains[1].attempts_per
    );
    assert_ne!(region(ALEPH), region(BET));
    let shas = BTreeSet::from([
        sha("base"),
        candidate_of(ALEPH, 0).commit_sha,
        candidate_of(BET, 0).commit_sha,
        sha("moved-head"),
        sha("proposal-aleph"),
        sha("proposal-bet"),
        sha("not-the-candidate"),
        sha("not-the-pinned-proposal"),
        sha("not-the-head"),
        sha("tree-aleph"),
    ]);
    assert_eq!(shas.len(), 10, "two roles share a literal");
    assert_ne!(started.registry_digest, String::new());
    assert_ne!(started.registry_digest, started.normalized_plan_digest);
}

#[test]
fn a_census_that_hits_its_ceiling_says_so() {
    let tight = CensusBounds {
        max_states: 3,
        ..CensusBounds::default()
    };
    let stopped = Census::explore(started(), vec![run_started_event()], tight, classes);
    assert!(stopped.truncated());
    assert!(stopped.states().len() <= 3);
    assert!(
        census().truncated(),
        "the shared census stops at its state ceiling"
    );

    let shallow = CensusBounds {
        max_trace: 2,
        ..CensusBounds::default()
    };
    let shallow = Census::explore(started(), vec![run_started_event()], shallow, classes);
    assert!(
        shallow.truncated(),
        "the trace ceiling stopped states with legal continuations, and the census says so"
    );
    assert!(shallow.states().len() > 1);
    assert_eq!(
        shallow.transitions().len(),
        classes(&started()).len(),
        "only the root was extended"
    );
    for state in shallow.states().iter().skip(1) {
        assert_eq!(state.trace.len(), 2);
        assert_eq!(
            shallow.outgoing(state.id).count(),
            0,
            "state {} sits at the trace ceiling and was extended anyway",
            state.id
        );
    }

    let closed = Census::explore(
        started(),
        vec![run_started_event()],
        CensusBounds::default(),
        dispatch_once_then_dead,
    );
    assert!(
        !closed.truncated(),
        "a space that closes under both ceilings is not reported truncated"
    );

    let stopped = Census::explore(
        started(),
        vec![run_started_event()],
        CensusBounds {
            max_states: 1,
            ..CensusBounds::default()
        },
        dispatch_once_then_dead,
    );
    assert!(stopped.truncated());
    assert!(
        !stopped
            .refused_labels()
            .contains("task_dispatched/aleph/g0"),
        "an offer the fold accepted and the state ceiling cut is not a refusal"
    );
    assert!(
        stopped
            .accepted_labels()
            .contains("task_dispatched/aleph/g0"),
        "it is an acceptance of the fold's, whatever became of its destination"
    );
}

#[test]
fn a_transaction_class_is_reachable_and_blocks_the_run_from_ending() {
    let census = census();
    let with_transaction: Vec<&CensusState> = census
        .states()
        .iter()
        .filter(|state| state.fold.transaction().is_some())
        .collect();
    assert!(
        !with_transaction.is_empty(),
        "no state held an unresolved transaction"
    );
    for state in &with_transaction {
        assert_eq!(
            state.outcome,
            DerivedOutcome::NotEnding,
            "state {}",
            state.id
        );
    }
    let classes_seen: BTreeSet<&'static str> = with_transaction
        .iter()
        .map(|state| {
            match state
                .fold
                .transaction()
                .map(|transaction| &transaction.class)
            {
                Some(TransactionClass::VerificationStarted { .. }) => "verification",
                Some(TransactionClass::Prepared { .. }) => "prepared",
                None => "none",
            }
        })
        .collect();
    assert_eq!(
        classes_seen,
        BTreeSet::from(["verification", "prepared"]),
        "{classes_seen:?}"
    );
}

fn state_at(id: usize, fold: TopologyFold, outcome: DerivedOutcome) -> CensusState {
    CensusState {
        id,
        trace: Vec::new(),
        fold,
        outcome,
    }
}

fn fold_with(outcome: &DerivedOutcome) -> TopologyFold {
    census()
        .states_with(outcome)
        .first()
        .unwrap_or_else(|| panic!("no census state is {outcome:?}"))
        .fold
        .clone()
}

#[test]
fn the_totality_audit_reports_a_fold_error_a_normalisation_and_a_short_domain() {
    let ending = fold_with(&DerivedOutcome::Ending(RunOutcome::Complete));
    let not_ending = started();

    let sentinel = vec![
        state_at(0, not_ending.clone(), DerivedOutcome::NotEnding),
        state_at(1, ending.clone(), DerivedOutcome::FoldError),
    ];
    let audit = TotalityAudit::over(&sentinel);
    assert_eq!(audit.fold_errors, vec![1]);
    assert_eq!(audit.evaluated, vec![0, 1]);

    let normalised = vec![state_at(0, ending.clone(), DerivedOutcome::NotEnding)];
    let audit = TotalityAudit::over(&normalised);
    assert_eq!(audit.disagreements, vec![0]);
    assert!(audit.fold_errors.is_empty());
    assert_eq!((audit.not_ending, audit.ending), (0, 1));

    let short = vec![
        state_at(0, not_ending.clone(), DerivedOutcome::NotEnding),
        state_at(2, not_ending.clone(), DerivedOutcome::NotEnding),
    ];
    let audit = TotalityAudit::over(&short);
    assert_eq!(audit.evaluated, vec![0, 2]);
    assert_ne!(audit.evaluated, vec![0, 1]);

    let clean = vec![
        state_at(0, not_ending, DerivedOutcome::NotEnding),
        state_at(1, ending, DerivedOutcome::Ending(RunOutcome::Complete)),
    ];
    let audit = TotalityAudit::over(&clean);
    assert!(audit.fold_errors.is_empty() && audit.disagreements.is_empty());
    assert_eq!((audit.not_ending, audit.ending), (1, 1));
}

#[test]
fn the_census_transition_table_is_reproducible_from_the_folds_alone() {
    for member in family() {
        let census = member.census;
        let mut rows = 0usize;
        for state in census.states() {
            let recorded: Vec<&CensusTransition> = census.outgoing(state.id).collect();
            if state.trace.len() >= census.bounds().max_trace {
                assert!(
                    recorded.is_empty(),
                    "{}: state {} sits at the trace ceiling and was extended anyway",
                    member.name,
                    state.id
                );
                assert!(
                    !census.has_legal_transition(state.id),
                    "{}: state {} was never extended and reports a transition",
                    member.name,
                    state.id
                );
                continue;
            }
            let offers = (member.classes)(&state.fold);
            assert_eq!(
                recorded.len(),
                offers.len(),
                "{}: state {} recorded {} answers for {} offers",
                member.name,
                state.id,
                recorded.len(),
                offers.len()
            );
            let mut any_accepted = false;
            for (offer, row) in offers.iter().zip(&recorded) {
                assert_eq!(
                    row.from, state.id,
                    "{}: a row recorded at state {} names another source",
                    member.name, state.id
                );
                assert_eq!(
                    &*row.label, offer.label,
                    "{}: state {}",
                    member.name, state.id
                );
                match (state.fold.plan_transition(&offer.event), &row.outcome) {
                    (Err(error), TransitionOutcome::Refused { reason }) => {
                        assert_eq!(
                            &**reason,
                            error.to_string(),
                            "{}: state {}",
                            member.name,
                            state.id
                        );
                    }
                    (Ok(_), TransitionOutcome::Truncated) => {
                        any_accepted = true;
                        assert!(
                            census.truncated(),
                            "{}: state {}: a truncated offer in a census that does not say so",
                            member.name,
                            state.id
                        );
                    }
                    (Ok(delta), TransitionOutcome::Accepted { to }) => {
                        any_accepted = true;
                        let mut next = state.fold.clone();
                        next.apply_delta(delta);
                        let landed = &census.states()[*to];
                        assert_eq!(
                            fingerprint(&next),
                            fingerprint(&landed.fold),
                            "{}: state {} --{}--> {to} is not the state applying it reaches",
                            member.name,
                            state.id,
                            offer.label
                        );
                        assert_eq!(
                            landed.outcome,
                            next.derived_outcome(),
                            "{}: state {to} was recorded with an outcome its own fold does \
                             not give",
                            member.name
                        );
                    }
                    (Ok(_), answer) => panic!(
                        "{}: state {}: the fold accepts `{}` and the census recorded {answer:?}",
                        member.name, state.id, offer.label
                    ),
                    (Err(error), answer) => panic!(
                        "{}: state {}: the fold refuses `{}` with `{error}` and the census \
                         recorded {answer:?}",
                        member.name, state.id, offer.label
                    ),
                }
                rows += 1;
            }
            assert_eq!(
                census.has_legal_transition(state.id),
                any_accepted,
                "{}: state {}",
                member.name,
                state.id
            );
        }
        assert_eq!(
            rows,
            census.transitions().len(),
            "{}: the census holds a row no offer produced",
            member.name
        );
    }
}

#[test]
fn the_seed_state_is_evaluated_rather_than_assumed_not_ending() {
    let ended = census()
        .states()
        .iter()
        .find(|state| {
            state.fold.finished().is_some()
                && state.outcome == DerivedOutcome::Ending(RunOutcome::Complete)
        })
        .expect("the census reaches a completed run");
    let bounds = CensusBounds {
        max_trace: 0,
        ..CensusBounds::default()
    };
    let seeded = Census::explore(ended.fold.clone(), ended.trace.clone(), bounds, classes);
    assert_eq!(seeded.states().len(), 1, "nothing was extended");
    assert!(seeded.transitions().is_empty());
    assert!(
        !seeded.truncated(),
        "a completed run has no legal continuation for the zero trace ceiling to stop"
    );
    assert_eq!(
        seeded.states()[0].outcome,
        DerivedOutcome::Ending(RunOutcome::Complete),
        "the seed was assumed rather than evaluated"
    );
    let audit = seeded.totality_audit();
    assert_eq!(audit.evaluated, vec![0]);
    assert!(audit.disagreements.is_empty() && audit.fold_errors.is_empty());
    assert_eq!((audit.not_ending, audit.ending), (0, 1));
}

fn unresolvable_merge() -> TopologyEvent {
    ev(TopologyEventBody::TaskMerged {
        data: TaskMerged {
            sequence: SequenceId(0),
            merged_sha: sha("base"),
            satisfies: vec![ALEPH],
            lease_release: MergeLeaseRelease::Candidate {
                key: ALEPH,
                generation: GenerationId(0),
            },
        },
    })
}

fn only_refused(_: &TopologyFold) -> Vec<Candidate> {
    vec![Candidate::new(
        "task_merged/no-transaction",
        unresolvable_merge(),
    )]
}

fn dispatch_once_then_dead(fold: &TopologyFold) -> Vec<Candidate> {
    let mut out = only_refused(fold);
    if fold
        .task(ALEPH)
        .is_none_or(|task| task.generations.is_empty())
    {
        out.push(Candidate::new(
            "task_dispatched/aleph/g0",
            dispatch(ALEPH, 0),
        ));
    }
    out
}

#[test]
fn has_legal_transition_is_local_to_the_state_and_excludes_refusals() {
    let refusals = Census::explore(
        started(),
        vec![run_started_event()],
        CensusBounds::default(),
        only_refused,
    );
    assert_eq!(refusals.states().len(), 1);
    assert_eq!(refusals.transitions().len(), 1);
    assert!(matches!(
        refusals.transitions()[0].outcome,
        TransitionOutcome::Refused { .. }
    ));
    assert!(
        !refusals.has_legal_transition(0),
        "every offer at this state was refused"
    );

    let mixed = Census::explore(
        started(),
        vec![run_started_event()],
        CensusBounds::default(),
        dispatch_once_then_dead,
    );
    assert_eq!(mixed.states().len(), 2, "one live state and one dead one");
    assert!(mixed.has_legal_transition(0), "the root dispatches");
    assert!(
        !mixed.has_legal_transition(1),
        "the dispatched state has no accepted offer of its own"
    );
    assert_eq!(mixed.outgoing(1).count(), 1);
    assert!(!mixed.has_legal_transition(2));
    assert!(!mixed.has_legal_transition(usize::MAX));
}

#[test]
fn consumed_verification_defers_survive_publication() {
    use crate::engine::topology::ledger::{self, Fact, Row};
    let mut trace = deferred_verification_trace();
    let mut fold = replayed(&trace);
    let defers = |fold: &TopologyFold, trace: &[TopologyEvent]| {
        ledger::observe(
            fold,
            trace,
            &ledger::PhysicalInventory::default(),
            &ledger::ProcessLocal::default(),
        )
        .observation(Row::R14)
        .and_then(|observation| observation.part("verification_defers"))
    };
    assert_eq!(
        defers(&fold, &trace),
        Some(Fact::Present(1)),
        "one outage deferred the candidate: one unit consumed"
    );
    for label in [
        "defer_wait_elapsed",
        "merge_verification_started/stale/aleph/g0",
        "merge_prepared/stale_clean/match/aleph/g0",
        "task_merged/aleph/g0",
    ] {
        let candidate = classes(&fold)
            .into_iter()
            .find(|candidate| candidate.label == label)
            .unwrap_or_else(|| panic!("the classes offer no `{label}` here"));
        let delta = fold
            .plan_transition(&candidate.event)
            .unwrap_or_else(|error| panic!("`{label}` is accepted here: {error}"));
        fold.apply_delta(delta);
        trace.push(candidate.event);
    }
    assert!(
        fold.queue()
            .is_some_and(crate::topology::queue::CandidateQueue::is_empty),
        "the candidate left the queue at `task_merged`"
    );
    assert_eq!(
        defers(&fold, &trace),
        Some(Fact::Present(1)),
        "the consumed unit survives the candidate's publication: R14 reads it from the \
         durable prefix, not from the queue entry `task_merged` removed"
    );
}

fn queued_candidate_at(base: CommitSha, commit: CommitSha) -> Vec<TopologyEvent> {
    let mut fold = started();
    let mut trace = vec![run_started_event()];
    for event in [
        dispatch_at(ALEPH, 0, region(ALEPH), base.clone()),
        attempt_started(&fold, ALEPH, 0, 1),
        candidate_prepared_at(ALEPH, 0, 1, region(ALEPH), base, commit.clone()),
        candidate_created_of(candidate_at(ALEPH, 0, commit)),
    ] {
        let delta = fold
            .plan_transition(&event)
            .unwrap_or_else(|error| panic!("a candidate-side prefix applies: {error}"));
        fold.apply_delta(delta);
        trace.push(event);
    }
    trace
}

fn fast_publication(base: CommitSha, commit: CommitSha) -> TopologyEvent {
    merge_prepared_for(
        0,
        candidate_at(ALEPH, 0, commit.clone()),
        PreparedDisposition::Fast,
        base,
        commit,
        None,
        VerificationSource::CandidatePrepared {
            key: ALEPH,
            generation: GenerationId(0),
        },
        vec![ALEPH],
    )
}

fn prepared_record(fold: &TopologyFold) -> PreparedCandidate {
    fold.task(ALEPH)
        .and_then(|task| task.generations.first())
        .and_then(|generation| generation.candidate.clone())
        .expect("a candidate-side witness leg prepares a candidate")
}

enum WitnessShape {
    OneField { from: String, to: String },
    OneLabel { from: String, to: String },
    OneRegion,
    OneAppend,
    Reordered,
}

enum RecordedOperand {
    Base,
    Commit,
}

impl RecordedOperand {
    fn copied(&self, from: &PreparedCandidate, mut into: PreparedCandidate) -> PreparedCandidate {
        match self {
            Self::Base => into.base_sha = from.base_sha.clone(),
            Self::Commit => into.candidate.commit_sha = from.candidate.commit_sha.clone(),
        }
        into
    }
}

struct RelationWitness {
    relation: &'static str,
    left: Vec<TopologyEvent>,
    right: Vec<TopologyEvent>,
    shape: WitnessShape,
    opposed: Option<(TopologyEvent, TopologyEvent)>,
    recorded: Option<RecordedOperand>,
}

fn abstraction_witnesses() -> Vec<RelationWitness> {
    let base = queued_candidate_trace(region(ALEPH));
    let verification = |pin: &str, head: CommitSha, proposed: CommitSha| {
        let mut trace = base.clone();
        trace.push(verification_started(0, ALEPH, 0, pin, head, proposed));
        trace
    };
    let deferred = {
        let mut trace = verification("prepared/0", sha("moved-head"), sha("proposal-aleph"));
        trace.push(verification_deferred_by_outage(0, 1));
        trace
    };
    let mut woken = deferred.clone();
    woken.push(ev(TopologyEventBody::DeferWaitElapsed {
        data: DeferWaitElapsed4 {
            waited_ms: 30_000,
            round: 1,
        },
    }));

    let mut aleph_first = vec![run_started_event()];
    let mut bet_first = vec![run_started_event()];
    for key in [ALEPH, BET] {
        let mut fold = started();
        let mut leg = Vec::new();
        for event in [
            dispatch(key, 0),
            attempt_started(&fold, key, 0, 1),
            candidate_prepared(key, 0, 1),
            candidate_created(key, 0),
        ] {
            if let Ok(delta) = fold.plan_transition(&event) {
                fold.apply_delta(delta);
            }
            leg.push(event);
        }
        if key == ALEPH {
            aleph_first.splice(1..1, leg.clone());
            bet_first.extend(leg);
        } else {
            aleph_first.extend(leg.clone());
            bet_first.splice(1..1, leg);
        }
    }

    let shared_commit = candidate_of(ALEPH, 0).commit_sha;
    let base_a = sha("candidate-base-a");
    let base_b = sha("candidate-base-b");
    let commit_one = sha("candidate-commit-one");
    let commit_two = sha("candidate-commit-two");

    vec![
        RelationWitness {
            relation: "the region a candidate's lease holds (A versus AB)",
            left: base.clone(),
            right: queued_candidate_trace(overlap_region()),
            shape: WitnessShape::OneRegion,
            opposed: None,
            recorded: None,
        },
        RelationWitness {
            relation: "merge_prepared: expected_head",
            left: verification("prepared/0", sha("moved-head"), sha("proposal-aleph")),
            right: verification("prepared/0", sha("other-head"), sha("proposal-aleph")),
            shape: WitnessShape::OneField {
                from: sha("moved-head").0,
                to: sha("other-head").0,
            },
            opposed: None,
            recorded: None,
        },
        RelationWitness {
            relation: "merge_prepared: proposed_sha",
            left: verification("prepared/0", sha("moved-head"), sha("proposal-aleph")),
            right: verification("prepared/0", sha("moved-head"), sha("other-proposal")),
            shape: WitnessShape::OneField {
                from: sha("proposal-aleph").0,
                to: sha("other-proposal").0,
            },
            opposed: None,
            recorded: None,
        },
        RelationWitness {
            relation: "merge_prepared: the pinned proposal ref",
            left: verification("prepared/0", sha("moved-head"), sha("proposal-aleph")),
            right: verification("prepared/9", sha("moved-head"), sha("proposal-aleph")),
            shape: WitnessShape::OneField {
                from: git_ref("prepared/0").0,
                to: git_ref("prepared/9").0,
            },
            opposed: None,
            recorded: None,
        },
        RelationWitness {
            relation: "verification_deferred on a queued candidate",
            left: deferred,
            right: woken,
            shape: WitnessShape::OneAppend,
            opposed: None,
            recorded: None,
        },
        RelationWitness {
            relation: "the queue's order",
            left: aleph_first,
            right: bet_first,
            shape: WitnessShape::Reordered,
            opposed: None,
            recorded: None,
        },
        RelationWitness {
            relation: "merge_prepared: the candidate's own base label",
            left: queued_candidate_at(base_a.clone(), shared_commit.clone()),
            right: queued_candidate_at(base_b.clone(), shared_commit.clone()),
            shape: WitnessShape::OneLabel {
                from: base_a.0.clone(),
                to: base_b.0.clone(),
            },
            opposed: Some((
                fast_publication(base_a, shared_commit.clone()),
                fast_publication(base_b, shared_commit),
            )),
            recorded: Some(RecordedOperand::Base),
        },
        RelationWitness {
            relation: "merge_prepared: the candidate's own commit label",
            left: queued_candidate_at(sha("base"), commit_one.clone()),
            right: queued_candidate_at(sha("base"), commit_two.clone()),
            shape: WitnessShape::OneLabel {
                from: commit_one.0.clone(),
                to: commit_two.0.clone(),
            },
            opposed: Some((
                fast_publication(sha("base"), commit_one),
                fast_publication(sha("base"), commit_two),
            )),
            recorded: Some(RecordedOperand::Commit),
        },
    ]
}

#[test]
fn the_abstraction_key_separates_states_that_differ_in_one_retained_relation() {
    let witnesses = abstraction_witnesses();
    assert!(witnesses.len() >= 8);
    for witness in &witnesses {
        let left = replayed(&witness.left);
        let right = replayed(&witness.right);
        let name = witness.relation;

        match &witness.shape {
            WitnessShape::OneField { from, to } => {
                assert_eq!(witness.left.len(), witness.right.len(), "{name}");
                let differing: Vec<usize> = (0..witness.left.len())
                    .filter(|index| witness.left[*index] != witness.right[*index])
                    .collect();
                assert_eq!(differing.len(), 1, "{name}: not one event");
                let index = differing[0];
                let before = format!("{:?}", witness.left[index].body);
                let after = format!("{:?}", witness.right[index].body);
                assert_ne!(before, after, "{name}");
                assert_eq!(
                    before.replace(from.as_str(), to.as_str()),
                    after,
                    "{name}: more than one field moved"
                );
            }
            WitnessShape::OneLabel { from, to } => {
                assert_eq!(witness.left.len(), witness.right.len(), "{name}");
                let differing = (0..witness.left.len())
                    .filter(|index| witness.left[*index] != witness.right[*index])
                    .count();
                assert!(
                    differing > 1,
                    "{name}: one event moved, so `OneField` is the honest shape and the \
                     stricter check"
                );
                let rendered = |trace: &[TopologyEvent]| {
                    trace
                        .iter()
                        .map(|event| format!("{:?}", event.body))
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                assert_eq!(
                    rendered(&witness.left).replace(from.as_str(), to.as_str()),
                    rendered(&witness.right),
                    "{name}: more than one label moved"
                );
            }
            WitnessShape::OneRegion => {
                assert_eq!(witness.left.len(), witness.right.len(), "{name}");
                let differing = (0..witness.left.len())
                    .filter(|index| witness.left[*index] != witness.right[*index])
                    .count();
                assert_eq!(differing, 1, "{name}: not one event");
            }
            WitnessShape::OneAppend => {
                assert_eq!(witness.right.len(), witness.left.len() + 1, "{name}");
                assert_eq!(
                    witness.right[..witness.left.len()],
                    witness.left[..],
                    "{name}"
                );
            }
            WitnessShape::Reordered => {
                assert_ne!(witness.left, witness.right, "{name}");
                let sorted = |trace: &[TopologyEvent]| {
                    let mut rendered: Vec<String> = trace
                        .iter()
                        .map(|event| format!("{:?}", event.body))
                        .collect();
                    rendered.sort();
                    rendered
                };
                assert_eq!(sorted(&witness.left), sorted(&witness.right), "{name}");
            }
        }

        if let Some(operand) = &witness.recorded {
            let (kept_left, kept_right) = (prepared_record(&left), prepared_record(&right));
            assert_ne!(
                kept_left, kept_right,
                "{name}: the two legs record the same candidate"
            );
            assert_eq!(
                operand.copied(&kept_left, kept_right),
                kept_left,
                "{name}: more than one recorded field moved"
            );
        }

        assert!(
            left.state() != right.state(),
            "{name}: the witness pair is one state, so it witnesses nothing"
        );
        assert_ne!(
            fingerprint(&left),
            fingerprint(&right),
            "the key does not read {name}"
        );

        if let Some((for_left, for_right)) = &witness.opposed {
            assert!(
                left.plan_transition(for_left).is_ok(),
                "{name}: the publication built from the left leg's own labels is refused \
                 there: {:?}",
                left.plan_transition(for_left).err()
            );
            assert!(
                right.plan_transition(for_left).is_err(),
                "{name}: the left leg's publication is accepted at the right leg too, so the \
                 two states answer it alike"
            );
            assert!(
                right.plan_transition(for_right).is_ok(),
                "{name}: the publication built from the right leg's own labels is refused \
                 there: {:?}",
                right.plan_transition(for_right).err()
            );
            assert!(
                left.plan_transition(for_right).is_err(),
                "{name}: the right leg's publication is accepted at the left leg too, so the \
                 two states answer it alike"
            );
        }
    }
    let named: BTreeSet<&str> = witnesses.iter().map(|witness| witness.relation).collect();
    assert_eq!(named.len(), witnesses.len());
    assert_eq!(
        witnesses
            .iter()
            .filter(|witness| witness.opposed.is_some() && witness.recorded.is_some())
            .count(),
        2,
        "the candidate's base and the candidate's commit each owe an opposed publication"
    );
}

#[test]
fn an_overlapping_region_is_explored_and_changes_a_transition_answer() {
    let census = Census::explore(
        started_for(PlanShape::Join),
        vec![run_started_event_for(PlanShape::Join)],
        CensusBounds::default(),
        overlap_classes,
    );
    assert!(!census.truncated());

    let parked: Vec<&CensusState> = census
        .states()
        .iter()
        .filter(|state| {
            state
                .fold
                .open_questions()
                .is_some_and(|open| !open.is_empty())
                && state.fold.transaction().is_none()
                && state.fold.finished().is_none()
        })
        .collect();
    assert_eq!(
        parked.len(),
        2,
        "A and AB reached {} parked state(s), not two",
        parked.len()
    );

    let holds_bet = |state: &CensusState| {
        state.trace.iter().any(|event| match &event.body {
            TopologyEventBody::CandidatePrepared { data } => data.actual_paths == overlap_region(),
            _ => false,
        })
    };
    let wide = parked
        .iter()
        .find(|state| holds_bet(state))
        .expect("one parked state took region AB");
    let narrow = parked
        .iter()
        .find(|state| !holds_bet(state))
        .expect("one parked state took region A");

    assert_eq!(wide.trace.len(), narrow.trace.len());
    let differing: Vec<usize> = (0..wide.trace.len())
        .filter(|index| wide.trace[*index] != narrow.trace[*index])
        .collect();
    assert_eq!(differing, vec![3], "more than the region moved");

    assert_ne!(wide.id, narrow.id);
    assert_eq!(narrow.outcome, DerivedOutcome::NotEnding);
    assert_eq!(wide.outcome, DerivedOutcome::Ending(RunOutcome::Parked));
    let answer = |state: &CensusState| {
        census
            .outgoing(state.id)
            .find(|transition| &*transition.label == "run_finished/Parked")
            .map(|transition| matches!(transition.outcome, TransitionOutcome::Accepted { .. }))
            .unwrap_or_else(|| panic!("state {} never offered run_finished", state.id))
    };
    assert!(!answer(narrow), "region A leaves bet dispatchable");
    assert!(answer(wide), "region AB blocks bet and the run parks");
    assert_ne!(region(ALEPH), overlap_region());
    assert_ne!(region(BET), overlap_region());
}
