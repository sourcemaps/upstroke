use super::*;

#[test]
fn the_prefix_reports_its_truncation_and_every_seeded_census_closes() {
    let bounds = CensusBounds::default();
    let members = family();
    let prefix = &members[0];
    assert_eq!(prefix.name, "prefix");
    assert!(!prefix.restricted);
    assert_eq!(prefix.shape, MAIN_SHAPE);
    assert!(
        prefix.census.truncated() && prefix.census.states().len() == bounds.max_states,
        "the prefix explores to its stated state ceiling of {} and reports truncation",
        bounds.max_states
    );
    let prefix_reached = reached_dimensions(&[prefix.census]);
    let mut seeded = 0usize;
    for member in members.iter().filter(|member| member.restricted) {
        seeded += 1;
        let census = member.census;
        assert!(
            !census.truncated(),
            "{}: a seeded census closes, and this one reports truncation",
            member.name
        );
        assert!(
            census.states().len() < census.bounds().max_states,
            "{}: the frontier was exhausted before the state ceiling: {} states under a \
             ceiling of {}",
            member.name,
            census.states().len(),
            census.bounds().max_states
        );
        assert!(
            census
                .states()
                .iter()
                .all(|state| state.trace.len() < census.bounds().max_trace),
            "{}: no explored state sits at the trace ceiling",
            member.name
        );
        assert!(
            !member.reaches.is_empty(),
            "{}: a seeded census names the dimensions it exists for",
            member.name
        );
        let reached = reached_dimensions(&[census]);
        for name in member.reaches {
            let bound = declared_bound(name);
            assert_eq!(
                reached[name], bound,
                "{}: reaches `{name}` at its declared bound {bound}",
                member.name
            );
        }
    }
    let seeded_shapes: BTreeSet<PlanShape> = members
        .iter()
        .filter(|member| member.restricted)
        .map(|member| member.shape)
        .collect();
    assert_eq!(
        seeded_shapes,
        PlanShape::ALL.into_iter().collect::<BTreeSet<_>>(),
        "one seeded census closes for each plan shape the bounds line names"
    );
    assert_eq!(
        seeded,
        PlanShape::ALL.len(),
        "one seeded census per plan shape, and no shape seeded twice"
    );
    let unreached: Vec<&str> = bounds
        .dimensions()
        .iter()
        .filter(|(name, bound)| prefix_reached[*name] < *bound)
        .map(|(name, _)| *name)
        .collect();
    for name in &unreached {
        assert!(
            members
                .iter()
                .any(|member| member.restricted && member.reaches.contains(name)),
            "`{name}`: the prefix reaches {} of {} at its ceiling and no seeded census names \
             it",
            prefix_reached[*name],
            declared_bound(name)
        );
    }
    assert!(
        unreached.is_empty(),
        "the prefix alone reaches every declared bound at its state ceiling of {}, so no \
         dimension is left for a seeded census to exist for; it reached {prefix_reached:?}, \
         and a dimension it missed would need a seeded census named for it: {unreached:?}",
        bounds.max_states
    );
}

#[test]
fn the_derived_outcome_is_total_over_every_explored_state() {
    for member in family() {
        let census = member.census;
        assert!(!census.states().is_empty());
        let audit = census.totality_audit();

        let reached: BTreeSet<usize> =
            std::iter::once(0)
                .chain(census.transitions().iter().filter_map(
                    |transition| match transition.outcome {
                        TransitionOutcome::Accepted { to } => Some(to),
                        TransitionOutcome::Refused { .. } | TransitionOutcome::Truncated => None,
                    },
                ))
                .collect();
        assert_eq!(
            audit.evaluated,
            (0..census.states().len()).collect::<Vec<_>>(),
            "one evaluation per explored state, in order, and no more"
        );
        assert_eq!(
            audit.evaluated.iter().copied().collect::<BTreeSet<_>>(),
            reached,
            "the states that were evaluated and the states the transitions reach are not the \
         same set"
        );

        assert!(
            audit.fold_errors.is_empty(),
            "the arm the design argues is unreachable was reached at states {:?}, the first after \
         {:?}",
            audit.fold_errors,
            audit.fold_errors.first().map(|id| census.states()[*id]
                .trace
                .iter()
                .map(|event| event.body.kind())
                .collect::<Vec<_>>())
        );
        assert!(
            audit.disagreements.is_empty(),
            "the recorded outcome and a fresh evaluation of the same fold disagree at {:?}",
            audit.disagreements
        );
        assert_eq!(
            audit.not_ending + audit.ending,
            census.states().len(),
            "every explored state answered exactly one of the two"
        );
        let (not_ending, ending) = (audit.not_ending, audit.ending);
        assert!(not_ending > 0 && ending > 0, "{not_ending}/{ending}");

        for state in census.states() {
            let fold = &state.fold;
            let common = common(fold);
            let halting = fold.halted_at().is_some();
            let budget = fold
                .budget_stop()
                .is_some_and(|stop| Some(stop.epoch) == fold.epoch());
            if !common {
                assert_eq!(
                    state.outcome,
                    DerivedOutcome::NotEnding,
                    "state {}: a run with open work is not ending",
                    state.id
                );
            } else if halting {
                assert_eq!(
                    state.outcome,
                    DerivedOutcome::Ending(RunOutcome::Halted),
                    "state {}: halt outranks everything",
                    state.id
                );
            } else if budget {
                assert_eq!(
                    state.outcome,
                    DerivedOutcome::Ending(RunOutcome::BudgetExceeded),
                    "state {}: budget outranks parked and complete",
                    state.id
                );
            } else if backoff_pending(fold) {
                assert_eq!(
                    state.outcome,
                    DerivedOutcome::NotEnding,
                    "state {}: pending backoff blocks Parked and Complete",
                    state.id
                );
            } else if complete_shape(fold) {
                assert_eq!(
                    state.outcome,
                    DerivedOutcome::Ending(RunOutcome::Complete),
                    "state {}: nothing is open and nothing is asked",
                    state.id
                );
            }
            let kinds: Vec<&str> = state.trace.iter().map(|event| event.body.kind()).collect();
            match &state.outcome {
                DerivedOutcome::Ending(RunOutcome::Parked) => {
                    assert!(
                        questions_open(fold),
                        "state {}: parked with no question open: {kinds:?}",
                        state.id
                    );
                    assert!(!backoff_pending(fold), "state {}: {kinds:?}", state.id);
                    assert!(common, "state {}: {kinds:?}", state.id);
                }
                DerivedOutcome::Ending(RunOutcome::Complete) => {
                    assert!(
                        !questions_open(fold),
                        "state {}: complete with a question open: {kinds:?}",
                        state.id
                    );
                    assert!(complete_shape(fold), "state {}: {kinds:?}", state.id);
                }
                DerivedOutcome::Ending(RunOutcome::Halted) => {
                    assert!(halting, "state {}: {kinds:?}", state.id);
                }
                DerivedOutcome::Ending(RunOutcome::BudgetExceeded) => {
                    assert!(budget && !halting, "state {}: {kinds:?}", state.id);
                }
                DerivedOutcome::NotEnding | DerivedOutcome::FoldError => {}
            }
        }
    }
}

#[test]
fn a_state_with_admissible_work_and_no_budget_exceeded_classifies_not_ending() {
    for member in family() {
        let census = member.census;
        let mut before = 0;
        let mut after = 0;
        for state in census.states() {
            let fold = &state.fold;
            let has_record = fold.budget_stop().is_some();
            if !has_record && fold.halted_at().is_none() {
                assert_ne!(
                    state.outcome,
                    DerivedOutcome::Ending(RunOutcome::BudgetExceeded),
                    "state {}: a run that recorded no budget_exceeded cannot end for budget",
                    state.id
                );
            }
            let admissible_work = every_key(fold).iter().any(|key| {
                fold.task(*key).is_some_and(|task| {
                    task.generations
                        .iter()
                        .any(|generation| generation.class != GenerationClass::Closed)
                })
            });
            if admissible_work && !has_record {
                assert_eq!(
                    state.outcome,
                    DerivedOutcome::NotEnding,
                    "state {}",
                    state.id
                );
                before += 1;
            }
            if has_record && fold.halted_at().is_none() && common(fold) {
                assert_eq!(
                    state.outcome,
                    DerivedOutcome::Ending(RunOutcome::BudgetExceeded),
                    "state {}: once common holds, the record decides",
                    state.id
                );
                after += 1;
            }
        }
        assert!(
            before > 0,
            "{}: no pre-budget_exceeded prefix was explored",
            member.name
        );
        if member.restricted {
            assert!(
                census
                    .states()
                    .iter()
                    .all(|state| (member.classes)(&state.fold)
                        .iter()
                        .all(|candidate| candidate.label != "budget_exceeded")),
                "{}: a restricted generator that offers `budget_exceeded` nowhere",
                member.name
            );
            assert_eq!(
                after, 0,
                "{}: no post-budget_exceeded state, since its generator offers none",
                member.name
            );
        } else {
            assert!(
                after > 0,
                "{}: no post-budget_exceeded state was explored",
                member.name
            );
        }
    }
}

#[test]
fn every_deferred_state_has_a_legal_next_transition() {
    for member in family() {
        let census = member.census;
        let mut deferred_states = 0;
        let mut at_ceiling = 0;
        let mut below_ceiling = 0;
        let mut ceiling_wakes = 0;
        let mut ceiling_closes = 0;
        for state in census.states() {
            if !backoff_pending(&state.fold) || state.fold.finished().is_some() {
                continue;
            }
            deferred_states += 1;
            let at_the_ceiling = state.trace.len() >= census.bounds().max_trace;
            let accepted: BTreeSet<String> = (member.classes)(&state.fold)
                .into_iter()
                .filter(|candidate| state.fold.plan_transition(&candidate.event).is_ok())
                .map(|candidate| candidate.label)
                .collect();
            if at_the_ceiling {
                at_ceiling += 1;
                assert_eq!(
                    census.outgoing(state.id).count(),
                    0,
                    "state {} sits at the trace ceiling and was extended anyway",
                    state.id
                );
            } else {
                below_ceiling += 1;
                let recorded: BTreeSet<String> = census
                    .outgoing(state.id)
                    .filter(|transition| {
                        matches!(
                            transition.outcome,
                            TransitionOutcome::Accepted { .. } | TransitionOutcome::Truncated
                        )
                    })
                    .map(|transition| transition.label.to_string())
                    .collect();
                assert_eq!(
                    recorded, accepted,
                    "state {}: the recorded offers and the fold disagree about what is accepted \
                 here",
                    state.id
                );
                assert_eq!(
                    census.has_legal_transition(state.id),
                    !accepted.is_empty(),
                    "state {}: the accessor and the fold disagree about whether anything is \
                 accepted here",
                    state.id
                );
            }
            assert!(
                !accepted.is_empty(),
                "state {} has a deferred item and no way out: {:?}",
                state.id,
                state
                    .trace
                    .iter()
                    .map(|event| event.body.kind())
                    .collect::<Vec<_>>()
            );
            let halting = state.fold.halted_at().is_some();
            let stopped = state.fold.budget_stop().is_some();
            if !halting && !stopped {
                assert!(
                    accepted.contains("defer_wait_elapsed"),
                    "state {}: an unhalted, unstopped backoff wakes: {accepted:?}",
                    state.id
                );
                ceiling_wakes += usize::from(at_the_ceiling);
            } else {
                assert!(
                    !accepted.contains("defer_wait_elapsed"),
                    "state {}: halt and budget outrank backoff: {accepted:?}",
                    state.id
                );
                assert!(
                    accepted.iter().any(|label| {
                        [
                            "attempt_finished/",
                            "attempt_interrupted",
                            "candidate_prepared/",
                            "generation_closed/",
                            "task_candidate_created/",
                            "merge_prepared/",
                            "task_merged/",
                            "run_finished/",
                        ]
                        .iter()
                        .any(|closure| label.starts_with(closure))
                    }),
                    "state {}: a halted or stopped backoff closes: {accepted:?}\n  \
                 outcome={:?} halted={:?} stop={:?}\n  trace={:?}",
                    state.id,
                    state.outcome,
                    state.fold.halted_at(),
                    state.fold.budget_stop(),
                    state
                        .trace
                        .iter()
                        .map(|e| e.body.kind())
                        .collect::<Vec<_>>(),
                );
                ceiling_closes += usize::from(at_the_ceiling);
            }
        }
        if member.restricted {
            assert_eq!(
                (deferred_states, at_ceiling, below_ceiling),
                (0, 0, 0),
                "{}: its generator offers no deferral, so no deferred state exists in it, and \
             this says so",
                member.name
            );
            continue;
        }
        assert!(
            deferred_states > 0,
            "{}: no deferred state was explored",
            member.name
        );
        assert!(
            below_ceiling > 0,
            "every deferred state sat at the trace ceiling, so the recorded table was never \
         cross-checked against the fold"
        );
        assert_eq!(
            (at_ceiling, ceiling_wakes, ceiling_closes),
            (0, 0, 0),
            "the prefix stops at its state ceiling long before its trace ceiling; the trace \
         ceiling's own behaviour is `a_census_that_hits_its_ceiling_says_so`'s"
        );

        assert!(
            census.states().iter().any(|state| {
                state.fold.queue().is_some_and(|queue| {
                    queue
                        .entries()
                        .iter()
                        .any(|entry| entry.verification_deferred)
                })
            }),
            "the generator's verification deferrals reach a verification-deferred candidate in \
         the prefix; its way out is asserted above like every other deferred state's"
        );
    }
}

fn deferral_classes(fold: &TopologyFold) -> Vec<Candidate> {
    let mut out = overlap_classes(fold);
    out.retain(|candidate| !candidate.label.starts_with("candidate_prepared/region-ab"));
    out.push(Candidate::new(
        "merge_verification_unavailable/deferred",
        verification_deferred_by_outage(0, 1),
    ));
    out.push(Candidate::new(
        "defer_wait_elapsed",
        ev(TopologyEventBody::DeferWaitElapsed {
            data: DeferWaitElapsed4 {
                waited_ms: 30_000,
                round: 1,
            },
        }),
    ));
    out
}

#[test]
fn a_verification_deferred_candidate_is_a_deferred_state_with_a_way_out() {
    let census = Census::explore(
        started_for(PlanShape::Join),
        vec![run_started_event_for(PlanShape::Join)],
        CensusBounds::default(),
        deferral_classes,
    );
    assert!(!census.truncated());
    let deferred: Vec<&CensusState> = census
        .states()
        .iter()
        .filter(|state| {
            state.fold.queue().is_some_and(|queue| {
                queue
                    .entries()
                    .iter()
                    .any(|entry| entry.verification_deferred)
            })
        })
        .collect();
    assert!(
        !deferred.is_empty(),
        "no candidate was verification-deferred"
    );
    for state in &deferred {
        assert!(state.trace.len() < census.bounds().max_trace);
        assert!(state.fold.halted_at().is_none());
        assert!(state.fold.budget_stop().is_none());
        assert!(
            census.has_legal_transition(state.id),
            "state {} defers a verification and has no way out",
            state.id
        );
        let accepted: BTreeSet<&str> = census
            .outgoing(state.id)
            .filter(|transition| matches!(transition.outcome, TransitionOutcome::Accepted { .. }))
            .map(|transition| &*transition.label)
            .collect();
        assert!(
            accepted.contains("defer_wait_elapsed"),
            "state {}: {accepted:?}",
            state.id
        );
        assert!(
            !accepted.contains("merge_verification_started/aleph/g0"),
            "state {}: a deferred candidate was re-offered for verification",
            state.id
        );
        assert_eq!(
            state.outcome,
            DerivedOutcome::NotEnding,
            "state {}",
            state.id
        );
    }
}

#[test]
fn a_verification_and_a_declined_question_reach_one_state_in_either_order() {
    const STARTED: &str = "merge_verification_started/bet/g0";
    const DECLINED: &str = "question_answered/declined/aleph";
    let mut trace = vec![run_started_event_for(PlanShape::Join)];
    for key in [ALEPH, BET] {
        let fold = replayed_for(PlanShape::Join, &trace);
        trace.extend([
            dispatch(key, 0),
            attempt_started(&fold, key, 0, 1),
            candidate_prepared(key, 0, 1),
            candidate_created(key, 0),
        ]);
    }
    trace.push(raised_question(ALEPH));
    let census = Census::explore(
        replayed_for(PlanShape::Join, &trace),
        trace,
        CensusBounds::default(),
        |_| {
            vec![
                Candidate::new(
                    STARTED,
                    verification_started(
                        0,
                        BET,
                        0,
                        "prepared/0",
                        sha("moved-head"),
                        sha("proposal-bet"),
                    ),
                ),
                Candidate::new(
                    DECLINED,
                    answer(
                        ALEPH,
                        &QuestionId::from("q-raised-aleph"),
                        crate::topology::events::Answer4::Declined {
                            decline_halts_run: false,
                        },
                    ),
                ),
            ]
        },
    );
    assert!(!census.truncated());

    let after = |id: usize, label: &str| {
        census
            .outgoing(id)
            .find(|transition| &*transition.label == label)
            .and_then(|transition| match transition.outcome {
                TransitionOutcome::Accepted { to } => Some(to),
                _ => None,
            })
            .unwrap_or_else(|| panic!("state {id} does not accept {label}"))
    };
    assert_eq!(
        after(after(0, STARTED), DECLINED),
        after(after(0, DECLINED), STARTED)
    );
    assert_eq!(census.states().len(), 4);
}
