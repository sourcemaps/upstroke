use super::*;

#[test]
fn every_plan_transition_arm_is_executed_by_the_census() {
    let arms = production_arms();
    assert_eq!(arms.len(), 27, "{arms:?}");
    let members = family();
    let executed: BTreeSet<&'static str> = members
        .iter()
        .flat_map(|member| member.census.transitions().iter())
        .map(|transition| transition.kind)
        .collect();
    let accepted: BTreeSet<&'static str> = members
        .iter()
        .flat_map(|member| member.census.transitions().iter())
        .filter(|transition| {
            matches!(
                transition.outcome,
                TransitionOutcome::Accepted { .. } | TransitionOutcome::Truncated
            )
        })
        .map(|transition| transition.kind)
        .collect();
    assert_eq!(
        executed, arms,
        "the arms the census executed and the arms the dispatch has"
    );
    let mut never_accepted: Vec<&str> = arms.difference(&accepted).copied().collect();
    never_accepted.sort_unstable();
    assert_eq!(
        never_accepted,
        vec!["run_started"],
        "every arm but the started run's refusal is executed by an acceptance too"
    );
}

fn expected_dependency_keys(shape: PlanShape) -> Vec<Vec<TaskKey>> {
    match shape {
        PlanShape::Chain => vec![vec![], vec![ALEPH], vec![BET]],
        PlanShape::FanOut => vec![vec![], vec![ALEPH], vec![ALEPH]],
        PlanShape::Join => vec![vec![], vec![], vec![ALEPH, BET]],
    }
}

#[test]
fn every_plan_shape_is_explored() {
    for shape in PlanShape::ALL
        .into_iter()
        .filter(|shape| *shape != MAIN_SHAPE)
    {
        let census = Census::explore(
            started_for(shape),
            vec![run_started_event_for(shape)],
            CensusBounds {
                max_states: 3_000,
                ..CensusBounds::default()
            },
            classes,
        );
        assert!(
            census.truncated(),
            "{}: stops at its state ceiling",
            shape.name()
        );
        assert!(
            family().iter().any(|member| {
                member.restricted && member.shape == shape && !member.census.truncated()
            }),
            "{}: the full generator's exploration of this shape is truncated by design; its \
             closing exploration is the family's seeded member",
            shape.name()
        );
        let audit = census.totality_audit();
        assert!(audit.fold_errors.is_empty(), "{}", shape.name());
        let reached: BTreeSet<String> = census
            .states()
            .iter()
            .filter_map(|state| match &state.outcome {
                DerivedOutcome::Ending(outcome) => Some(format!("{outcome:?}")),
                _ => None,
            })
            .collect();
        for outcome in ["Complete", "Halted", "BudgetExceeded", "Parked"] {
            assert!(
                reached.contains(outcome),
                "{}: {outcome} unreached: {reached:?}",
                shape.name()
            );
        }
        let deps: Vec<Vec<TaskKey>> = started_for(shape)
            .registry()
            .expect("started")
            .entries()
            .iter()
            .map(|entry| entry.deps.clone())
            .collect();
        assert_eq!(deps, expected_dependency_keys(shape), "{}", shape.name());
        for state in census.states() {
            assert_eq!(
                classify(&state.fold),
                classify(&TopologyFold::replay(inputs_for(shape), &state.trace).expect("replays")),
                "{}: state {} classifies differently live and on replay",
                shape.name(),
                state.id
            );
        }
    }
}

#[test]
fn every_plan_shape_is_a_closing_member_of_the_family() {
    assert_eq!(
        PlanShape::ALL
            .iter()
            .map(|shape| shape.name())
            .collect::<BTreeSet<_>>(),
        BTreeSet::from(["chain", "fan-out", "join"]),
        "the shapes the bounds line names"
    );
    let members = family();
    let prefix = &members[0];
    assert!(!prefix.restricted && prefix.shape == MAIN_SHAPE);
    for member in &members {
        let root = &member.census.states()[0];
        let deps: Vec<Vec<TaskKey>> = root
            .fold
            .registry()
            .expect("started")
            .entries()
            .iter()
            .filter(|entry| entry.origin == crate::topology::registry::Origin::Original)
            .map(|entry| entry.deps.clone())
            .collect();
        assert_eq!(
            deps,
            expected_dependency_keys(member.shape),
            "{}: the member's declared shape is the shape its fold was started with",
            member.name
        );
        let replayed =
            TopologyFold::replay(inputs_for(member.shape), &root.trace).unwrap_or_else(|error| {
                panic!(
                    "{}: the seed replays under its shape's inputs: {error}",
                    member.name
                )
            });
        assert!(
            replayed.state() == root.fold.state(),
            "{}: the seed's fold is the state its trace replays to",
            member.name
        );
    }
    for shape in PlanShape::ALL {
        let closing: Vec<&FamilyMember> = members
            .iter()
            .filter(|member| member.restricted && member.shape == shape)
            .collect();
        assert_eq!(
            closing.len(),
            1,
            "{}: exactly one seeded census closes for this shape: {:?}",
            shape.name(),
            closing.iter().map(|member| member.name).collect::<Vec<_>>()
        );
        let member = closing[0];
        assert!(
            !member.census.truncated(),
            "{}: its seeded census closes",
            shape.name()
        );
        let root = &member.census.states()[0].fold;
        let engaged = [ALEPH, BET, GIMEL]
            .iter()
            .filter(|key| {
                root.task(**key)
                    .is_some_and(|task| !task.generations.is_empty())
            })
            .count();
        assert!(
            engaged >= 2,
            "{}: the seed engages at least two originals, and this one engages {engaged}",
            shape.name()
        );
        assert!(
            member
                .census
                .states()
                .iter()
                .any(|state| { state.outcome == DerivedOutcome::Ending(RunOutcome::Complete) }),
            "{}: the shape's integration path reaches a completed run",
            shape.name()
        );
    }
}

#[test]
fn every_declared_dimension_is_reached_at_its_bound() {
    let bounds = CensusBounds::default();
    let rendered = format!("{bounds:#?}");
    let fields: BTreeSet<&str> = rendered
        .lines()
        .filter_map(|line| line.trim().split_once(':'))
        .map(|(name, _)| name)
        .filter(|name| *name != "max_trace" && *name != "max_states")
        .collect();
    assert_eq!(
        fields,
        bounds
            .dimensions()
            .iter()
            .map(|(name, _)| *name)
            .collect::<BTreeSet<_>>(),
        "a bound the struct declares and `dimensions()` does not"
    );

    let members = family();
    let shared = reached_dimensions(&[census()]);
    let by_member: Vec<(&str, BTreeMap<&'static str, u32>)> = members
        .iter()
        .map(|member| (member.name, reached_dimensions(&[member.census])))
        .collect();
    let together = reached_dimensions(
        &members
            .iter()
            .map(|member| member.census)
            .collect::<Vec<_>>(),
    );
    for (name, declared) in bounds.dimensions() {
        assert!(
            together[name] <= declared,
            "{name}: the family reached {} beyond the declared {declared}",
            together[name]
        );
        assert_eq!(
            together[name],
            declared,
            "{name}: declared {declared} and reached {} over the family's union ({:?}); a \
             boundary the family did not reach is not evidence it explored it",
            together[name],
            by_member
                .iter()
                .map(|(member, reached)| (*member, reached[name]))
                .collect::<Vec<_>>()
        );
        let by: Vec<&str> = members
            .iter()
            .filter(|member| reached_dimensions(&[member.census])[name] == declared)
            .map(|member| member.name)
            .collect();
        assert!(
            !by.is_empty(),
            "{name}: the union reaches the bound and no single member does"
        );
        assert!(
            members
                .iter()
                .filter(|member| member.reaches.contains(&name))
                .all(|member| by.contains(&member.name)),
            "{name}: a member that names this dimension does not reach it: reached by {by:?}"
        );
    }
    for (name, declared) in bounds.dimensions() {
        assert_eq!(
            shared[name], declared,
            "{name}: the prefix reaches this bound on its own at its state ceiling"
        );
    }
    let seeded = |shape: PlanShape| reached_dimensions(&[seeded_census(shape)]);
    let (chain, fan_out, join) = (
        seeded(PlanShape::Chain),
        seeded(PlanShape::FanOut),
        seeded(PlanShape::Join),
    );
    for (shape, reached) in [
        (PlanShape::Chain, &chain),
        (PlanShape::FanOut, &fan_out),
        (PlanShape::Join, &join),
    ] {
        assert_eq!(
            reached["sequences"],
            4,
            "{}: the seeded census consumes four sequences",
            shape.name()
        );
        assert_eq!(
            reached["repairs"],
            2,
            "{}: and registers two repairs",
            shape.name()
        );
        assert!(
            !seeded_census(shape).truncated(),
            "{}: the seeded census closes under its ceilings: {} states",
            shape.name(),
            seeded_census(shape).states().len()
        );
    }
    assert_eq!(
        fan_out["lineages"], 2,
        "fan-out: two lineages, one rejection of each dependent's candidate"
    );
    assert_eq!(
        join["lineages"], 2,
        "join: two lineages, one rejection of each root's candidate"
    );
    assert_eq!(
        chain["lineages"], 1,
        "chain: one lineage; the seed merges aleph, a rejected bet parks the run behind a \
         repair with no runnable rung that this generator never answers, and gimel's \
         rejections repair one lineage, so one root is rejected per path"
    );
}

fn merge_prepared_of(label: &str) -> MergePrepared {
    let candidate = classes(&started())
        .into_iter()
        .find(|candidate| candidate.label == label)
        .unwrap_or_else(|| panic!("the classes offer no `{label}`"));
    match candidate.event.body {
        TopologyEventBody::MergePrepared { data } => *data,
        other => panic!("`{label}` is a {:?}", other.kind()),
    }
}

fn merge_prepared_diff(left: &MergePrepared, right: &MergePrepared) -> Vec<&'static str> {
    let mut out = Vec::new();
    for (name, differs) in [
        ("sequence", left.sequence != right.sequence),
        ("disposition", left.disposition != right.disposition),
        ("expected_head", left.expected_head != right.expected_head),
        ("proposed_sha", left.proposed_sha != right.proposed_sha),
        ("key", left.key != right.key),
        ("generation", left.generation != right.generation),
        ("candidate_sha", left.candidate_sha != right.candidate_sha),
        ("candidate_ref", left.candidate_ref != right.candidate_ref),
        ("prepared_ref", left.prepared_ref != right.prepared_ref),
        (
            "verification_source",
            left.verification_source != right.verification_source,
        ),
        ("verification", left.verification != right.verification),
        ("satisfies", left.satisfies != right.satisfies),
    ] {
        if differs {
            out.push(name);
        }
    }
    out
}

#[test]
fn every_publication_negative_differs_from_its_positive_in_exactly_one_field() {
    let fast = merge_prepared_of("merge_prepared/fast/match/aleph/g0");
    let stale = merge_prepared_of("merge_prepared/stale_clean/match/aleph/g0");
    let present = merge_prepared_of("merge_prepared/already_present/match/aleph/g0");

    let rendered = format!("{fast:#?}");
    let fields: BTreeSet<&str> = rendered
        .lines()
        .filter_map(|line| line.trim().split_once(':'))
        .map(|(name, _)| name)
        .filter(|name| !name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase() || c == '_'))
        .collect();
    let mut every = fast.clone();
    every.sequence = SequenceId(97);
    every.disposition = PreparedDisposition::AlreadyPresent;
    every.expected_head = sha("nothing-alike");
    every.proposed_sha = sha("nothing-alike-either");
    every.key = BET;
    every.generation = GenerationId(9);
    every.candidate_sha = sha("nor-this");
    every.candidate_ref = git_ref("nor/this");
    every.prepared_ref = Some(git_ref("nor/that"));
    every.verification_source = VerificationSource::Verification {
        sequence: SequenceId(97),
    };
    every.verification = Some(VerificationRecord {
        verdict: VerificationVerdict::Passed,
        gates_passed: false,
        reviews: Vec::new(),
        detail: "different".to_owned(),
    });
    every.satisfies = vec![BET, ALEPH];
    assert_eq!(
        merge_prepared_diff(&fast, &every)
            .into_iter()
            .collect::<BTreeSet<_>>(),
        fields,
        "the field-by-field diff and the record's own fields are not the same list"
    );

    let census = census();
    let accepted = census.accepted_labels();
    let refused = census.refused_labels();
    for (positive, label, field) in [
        (
            &fast,
            "merge_prepared/fast/moved-head/aleph/g0",
            "expected_head",
        ),
        (
            &fast,
            "merge_prepared/fast/other-proposed/aleph/g0",
            "proposed_sha",
        ),
        (
            &fast,
            "merge_prepared/fast/with-pin/aleph/g0",
            "prepared_ref",
        ),
        (
            &fast,
            "merge_prepared/fast/with-verification/aleph/g0",
            "verification",
        ),
        (
            &stale,
            "merge_prepared/stale_clean/mismatch/aleph/g0",
            "proposed_sha",
        ),
        (
            &present,
            "merge_prepared/already_present/mismatch/aleph/g0",
            "proposed_sha",
        ),
    ] {
        let negative = merge_prepared_of(label);
        assert_eq!(
            merge_prepared_diff(positive, &negative),
            vec![field],
            "`{label}` is not its positive with one field moved"
        );
        assert!(refused.contains(label), "`{label}` was never refused");
        assert!(
            !accepted.contains(label),
            "`{label}` was accepted somewhere"
        );
    }
    for positive in [
        "merge_prepared/fast/match/aleph/g0",
        "merge_prepared/stale_clean/match/aleph/g0",
        "merge_prepared/already_present/match/aleph/g0",
    ] {
        assert!(
            accepted.contains(positive),
            "`{positive}` was never accepted"
        );
    }
}

#[test]
fn every_explored_state_classifies_and_the_classification_is_the_same_live_and_on_replay() {
    let members = family();
    let (mut finalize, mut reopen, mut recover) = (0, 0, 0);
    for (member, state) in members.iter().flat_map(|member| {
        member
            .census
            .states()
            .iter()
            .map(move |state| (member, state))
    }) {
        let live = classify(&state.fold);
        let from_prefix = classify(&replayed_for(member.shape, &state.trace));
        assert_eq!(
            live, from_prefix,
            "state {}: the live fold and the durable prefix classify differently",
            state.id
        );
        match (&live, state.fold.finished()) {
            (ResumeAction::FinalizeThenRefuse { outcome }, Some(finished)) => {
                assert!(
                    matches!(finished, RunOutcome::Complete | RunOutcome::Halted),
                    "state {}",
                    state.id
                );
                assert_eq!(outcome, finished, "state {}", state.id);
                finalize += 1;
            }
            (ResumeAction::Recover(plan), Some(finished)) => {
                assert!(
                    matches!(finished, RunOutcome::Parked | RunOutcome::BudgetExceeded),
                    "state {}: a Complete or Halted run is finalized, never recovered",
                    state.id
                );
                assert_eq!(plan.reopens.as_ref(), Some(finished), "state {}", state.id);
                reopen += 1;
            }
            (ResumeAction::Recover(plan), None) => {
                assert!(plan.reopens.is_none(), "state {}", state.id);
                assert_eq!(
                    plan.derived,
                    reachability::derived_label(&state.outcome),
                    "state {}",
                    state.id
                );
                recover += 1;
            }
            (ResumeAction::NotStarted, _) => {
                panic!("state {}: every census state has a run", state.id)
            }
            (ResumeAction::FinalizeThenRefuse { .. }, None) => {
                panic!(
                    "state {}: finalization needs a durable run_finished",
                    state.id
                )
            }
        }
    }
    assert!(
        finalize > 0 && reopen > 0 && recover > 0,
        "finalize {finalize}, reopen {reopen}, recover {recover}: each kind is explored"
    );
}

#[test]
fn every_fault_rows_durable_prefix_is_a_reachable_state_classified_as_its_resume_action() {
    let members = family();
    let mut reached: BTreeMap<FaultRow, usize> = BTreeMap::new();
    let mut reached_by_prefix: BTreeMap<FaultRow, usize> = BTreeMap::new();
    for (member, state) in members.iter().flat_map(|member| {
        member
            .census
            .states()
            .iter()
            .map(move |state| (member, state))
    }) {
        let action = classify(&state.fold);
        for row in rows_reached(&state.fold) {
            assert!(
                matches_row(row, &state.fold, &action),
                "state {}: a {} prefix classified as {}",
                state.id,
                reachability::row_name(row),
                reachability::action_label(&action)
            );
            if matches!(
                row,
                FaultRow::TScrub | FaultRow::TFailed | FaultRow::TReject
            ) {
                assert!(
                    !matches_row(row, &state.fold, &ResumeAction::Recover(Box::default())),
                    "state {}: a recovery that names nothing passes as {}'s resume action",
                    state.id,
                    reachability::row_name(row)
                );
            }
            *reached.entry(row).or_insert(0) += 1;
            if !member.restricted {
                *reached_by_prefix.entry(row).or_insert(0) += 1;
            }
        }
    }
    for row in [
        FaultRow::TRunstart,
        FaultRow::TDispatch,
        FaultRow::TAttempt,
        FaultRow::TCandObj,
        FaultRow::TCandRef,
        FaultRow::TScrub,
        FaultRow::TFailed,
        FaultRow::TFast,
        FaultRow::TProposal,
        FaultRow::TVerify,
        FaultRow::TPrepared,
        FaultRow::TAnswer,
        FaultRow::TFinish,
        FaultRow::TFinalize,
        FaultRow::TResume,
    ] {
        assert!(
            reached.get(&row).copied().unwrap_or(0) > 0,
            "{}: no explored state is this row's durable prefix",
            reachability::row_name(row)
        );
    }
    for row in [
        FaultRow::TReject,
        FaultRow::TRepairDispatch,
        FaultRow::TRetained,
        FaultRow::TRetry,
    ] {
        assert!(
            reached_by_prefix.get(&row).copied().unwrap_or(0) > 0,
            "{}: no explored state of the prefix is this row's durable prefix; the \
             rejections, retained settlements and resumed attempts the generator offers \
             reach it without a seed",
            reachability::row_name(row)
        );
    }
    for row in [FaultRow::TContainer, FaultRow::TAppend] {
        assert!(reachability::outside_the_fold(row));
        assert_eq!(reached.get(&row).copied().unwrap_or(0), 0);
    }
    assert_eq!(FaultRow::ALL.len(), 21);
}

fn conflict_rejection(fold: &TopologyFold) -> TopologyEvent {
    let rejected = crate::engine::topology::repair::merge_rejected(
        fold,
        &CensusIds,
        &candidate_of(ALEPH, 0),
        sha("base"),
        SequenceId(0),
        crate::topology::events::RejectionDisposition::Conflict {
            paths: region(ALEPH),
        },
        region(ALEPH),
    )
    .expect("a conflict rejection registers a repair of aleph");
    ev(TopologyEventBody::MergeRejected {
        data: Box::new(rejected),
    })
}

#[test]
fn a_rejection_and_its_repairs_dispatch_are_reachable_prefixes_classified_as_tabled() {
    let mut trace = queued_candidate_trace(region(ALEPH));
    let fold = replayed(&trace);
    let rejection = conflict_rejection(&fold);
    trace.push(rejection.clone());
    let rejected = replayed(&trace);
    let repair = TaskKey(3);
    assert_eq!(rejected.task_state(ALEPH), Some(TaskState::AwaitingRepair));
    assert_eq!(rejected.task_state(repair), Some(TaskState::Pending));
    assert!(
        rejected
            .leases()
            .expect("started")
            .lineages()
            .iter()
            .any(|lineage| lineage.root == ALEPH),
        "the rejection creates the lineage lease"
    );
    let action = classify(&rejected);
    assert!(
        rows_reached(&rejected).contains(&FaultRow::TReject),
        "{}",
        reachability::action_label(&action)
    );
    assert!(matches_row(FaultRow::TReject, &rejected, &action));
    assert_eq!(action, classify(&replayed(&trace)), "live equals replay");

    let TopologyEventBody::MergeRejected { data } = &rejection.body else {
        panic!("`conflict_rejection` builds a merge_rejected: {rejection:?}");
    };
    let dispatch = ev(TopologyEventBody::TaskDispatched {
        data: TaskDispatched {
            key: repair,
            generation: GenerationId(0),
            base_sha: sha("base"),
            worktree_path: "/tmp/census/repair".to_owned(),
            lease: LeaseGrant::InheritedLineage { root: ALEPH },
            source_candidate: Some(data.candidate.clone()),
        },
    });
    trace.push(dispatch);
    let dispatched = replayed(&trace);
    let action = classify(&dispatched);
    assert!(rows_reached(&dispatched).contains(&FaultRow::TRepairDispatch));
    assert!(matches_row(FaultRow::TRepairDispatch, &dispatched, &action));
    assert!(
        !matches_row(FaultRow::TDispatch, &dispatched, &action),
        "a repair's open generation is not an ordinary dispatch's"
    );
    let ResumeAction::Recover(plan) = &action else {
        panic!("{action:?}");
    };
    assert_eq!(
        plan.recreate_open
            .iter()
            .map(|open| (open.key, open.generation, open.lineage))
            .collect::<Vec<_>>(),
        vec![(repair.0, 0, true)]
    );

    let seeded = Census::explore(
        rejected.clone(),
        trace[..trace.len() - 1].to_vec(),
        CensusBounds {
            max_trace: trace.len() + 1,
            max_states: 500,
            ..CensusBounds::default()
        },
        |fold| {
            let mut out = classes(fold);
            out.retain(|candidate| !candidate.label.starts_with("task_dispatched/"));
            out.push(Candidate::new(
                "task_dispatched/repair/g0",
                ev(TopologyEventBody::TaskDispatched {
                    data: TaskDispatched {
                        key: repair,
                        generation: GenerationId(0),
                        base_sha: sha("base"),
                        worktree_path: "/tmp/census/repair".to_owned(),
                        lease: LeaseGrant::InheritedLineage { root: ALEPH },
                        source_candidate: Some(candidate_of(ALEPH, 0)),
                    },
                }),
            ));
            out
        },
    );
    assert!(seeded.truncated() && seeded.states().len() < 500);
    let mut reject = 0;
    let mut repair_dispatch = 0;
    for state in seeded.states() {
        let action = classify(&state.fold);
        assert_eq!(
            action,
            classify(&replayed(&state.trace)),
            "state {}",
            state.id
        );
        let rows = rows_reached(&state.fold);
        for row in &rows {
            assert!(
                matches_row(*row, &state.fold, &action),
                "state {}: {row:?}",
                state.id
            );
        }
        reject += usize::from(rows.contains(&FaultRow::TReject));
        repair_dispatch += usize::from(rows.contains(&FaultRow::TRepairDispatch));
    }
    assert!(
        reject > 0 && repair_dispatch > 0,
        "{reject}/{repair_dispatch}"
    );
    assert!(
        seeded
            .accepted_labels()
            .contains("task_dispatched/repair/g0"),
        "the repair dispatches in the exploration"
    );
}

#[test]
fn a_retained_generation_and_its_retry_are_reachable_prefixes_classified_as_tabled() {
    let started_fold = started();
    let mut trace = vec![
        run_started_event(),
        dispatch(ALEPH, 0),
        attempt_started(&started_fold, ALEPH, 0, 1),
        retained_settlement(ALEPH, 0, 1),
    ];
    let retained = replayed(&trace);
    assert!(
        retained.ready_retry(ALEPH),
        "the retaining incarnation may retry"
    );
    let action = classify(&retained);
    assert!(rows_reached(&retained).contains(&FaultRow::TRetained));
    assert!(matches_row(FaultRow::TRetained, &retained, &action));
    let ResumeAction::Recover(plan) = &action else {
        panic!("{action:?}");
    };
    assert_eq!(
        plan.close_retained
            .iter()
            .map(|closed| (closed.key, closed.generation))
            .collect::<Vec<_>>(),
        vec![(ALEPH.0, 0)]
    );

    trace.push(resumed_attempt(&retained, ALEPH, 0, 2));
    let retrying = replayed(&trace);
    let action = classify(&retrying);
    assert!(rows_reached(&retrying).contains(&FaultRow::TRetry));
    assert!(matches_row(FaultRow::TRetry, &retrying, &action));
    assert_eq!(action, classify(&replayed(&trace)), "live equals replay");

    let seeded = Census::explore(
        retained.clone(),
        trace[..trace.len() - 1].to_vec(),
        CensusBounds {
            max_trace: trace.len() + 1,
            max_states: 500,
            ..CensusBounds::default()
        },
        |fold| {
            let mut out = classes(fold);
            out.push(Candidate::new(
                "attempt_started/resumed/aleph/g0/a2",
                resumed_attempt(fold, ALEPH, 0, 2),
            ));
            out
        },
    );
    assert!(seeded.truncated() && seeded.states().len() < 500);
    let (mut retained_states, mut retry_states) = (0, 0);
    for state in seeded.states() {
        let action = classify(&state.fold);
        assert_eq!(
            action,
            classify(&replayed(&state.trace)),
            "state {}",
            state.id
        );
        let rows = rows_reached(&state.fold);
        for row in &rows {
            assert!(
                matches_row(*row, &state.fold, &action),
                "state {}: {row:?}",
                state.id
            );
        }
        retained_states += usize::from(rows.contains(&FaultRow::TRetained));
        retry_states += usize::from(rows.contains(&FaultRow::TRetry));
    }
    assert!(
        retained_states > 0 && retry_states > 0,
        "{retained_states}/{retry_states}"
    );
    assert!(
        seeded
            .accepted_labels()
            .contains("attempt_started/resumed/aleph/g0/a2"),
        "the same-session retry is accepted in the exploration"
    );
    assert!(
        seeded
            .refused_labels()
            .contains("attempt_started/aleph/g0/a2"),
        "and a retry that resumes no session is refused on a retained generation"
    );
}

fn resumed_with(runner: RunnerPolicy) -> TopologyEvent {
    ev(TopologyEventBody::RunResumed {
        data: Box::new(crate::topology::events::RunResumed4 {
            incarnation: IncarnationId("01J8ZQKB2M7NC5PQR0TVWXYZ99".to_owned()),
            runner,
            probed_agents: probed_agents(),
            upstroke_version: "0.2.0-census-resume".to_owned(),
        }),
    })
}

fn runner_variants() -> Vec<(&'static str, RunnerPolicy)> {
    let recorded = run_started().runner;
    let image = || {
        recorded
            .image
            .clone()
            .expect("the fixture records an image")
    };
    let mut variants = Vec::new();
    variants.push(("kind", {
        let mut other = recorded.clone();
        other.kind = RunnerKind::Host;
        other
    }));
    variants.push(("policy", {
        let mut other = recorded.clone();
        other.policy = RunnerContract::HostV1;
        other
    }));
    variants.push(("reference", {
        let mut other = recorded.clone();
        let mut moved = image();
        moved.reference = "ghcr.io/example/census-runner:3.5".to_owned();
        other.image = Some(moved);
        other
    }));
    variants.push(("id", {
        let mut other = recorded.clone();
        let mut moved = image();
        moved.id = format!("sha256:{}", "9".repeat(64));
        other.image = Some(moved);
        other
    }));
    variants.push(("digest", {
        let mut other = recorded.clone();
        let mut moved = image();
        moved.digest = None;
        other.image = Some(moved);
        other
    }));
    variants.push(("volumes", {
        let mut other = recorded.clone();
        other.credential_volumes = Some(BTreeMap::new());
        other
    }));
    variants.push(("image presence", {
        let mut other = recorded.clone();
        other.image = None;
        other
    }));
    variants
}

#[test]
fn run_resumed_is_accepted_with_an_identical_runner_and_refused_with_any_different_field() {
    let members = family();
    let identical = resumed_with(run_started().runner);
    let variants = runner_variants();
    assert_eq!(variants.len(), 7);
    let (mut accepted, mut over, mut refused) = (0, 0, 0);
    let union: Vec<(&FamilyMember, &CensusState)> = members
        .iter()
        .flat_map(|member| {
            member
                .census
                .states()
                .iter()
                .map(move |state| (member, state))
        })
        .collect();
    for (member, state) in &union {
        let over_already = matches!(
            state.fold.finished(),
            Some(RunOutcome::Complete | RunOutcome::Halted)
        );
        match state.fold.plan_transition(&identical) {
            Ok(delta) => {
                assert!(!over_already, "state {}: a finished run resumed", state.id);
                let mut next = state.fold.clone();
                next.apply_delta(delta);
                assert_eq!(
                    next.epoch().map(|epoch| epoch.0),
                    state.fold.epoch().map(|epoch| epoch.0 + 1),
                    "state {}",
                    state.id
                );
                assert!(next.budget_stop().is_none(), "state {}", state.id);
                assert!(next.finished().is_none(), "state {}", state.id);
                assert!(
                    [ALEPH, BET]
                        .iter()
                        .all(|key| next.task_state(*key) != Some(TaskState::Deferred)),
                    "state {}: the resume wakes every deferred task",
                    state.id
                );
                assert_eq!(
                    classify(&next),
                    classify(&{
                        let mut trace = state.trace.clone();
                        trace.push(identical.clone());
                        replayed_for(member.shape, &trace)
                    }),
                    "state {}: the resumed state classifies alike live and on replay",
                    state.id
                );
                accepted += 1;
            }
            Err(error) => {
                assert!(over_already, "state {}: {error}", state.id);
                over += 1;
            }
        }
        for (field, runner) in &variants {
            let error = state
                .fold
                .plan_transition(&resumed_with(runner.clone()))
                .expect_err("a different runner is refused");
            if !over_already {
                let text = error.to_string();
                assert!(
                    text.contains("runner") || text.contains("image") || text.contains("volume"),
                    "state {}: the {field} refusal names the identity: {text}",
                    state.id
                );
            }
            refused += 1;
        }
    }
    assert!(accepted > 0 && over > 0, "{accepted}/{over}");
    assert_eq!(refused, union.len() * variants.len());
}

#[test]
fn the_census_summary_names_every_fault_row_and_serializes() {
    let census = census();
    let summary = reachability::summarize(census, true);
    assert_eq!(summary.states, census.states().len());
    assert_eq!(summary.transitions, census.transitions().len());
    let counted = |wanted: fn(&TransitionOutcome) -> bool| {
        census
            .transitions()
            .iter()
            .filter(|transition| wanted(&transition.outcome))
            .count()
    };
    assert_eq!(
        summary.refused,
        counted(|outcome| matches!(outcome, TransitionOutcome::Refused { .. })),
        "the summary's refusals are the fold's refusals and nothing else"
    );
    assert_eq!(
        summary.accepted,
        counted(|outcome| matches!(outcome, TransitionOutcome::Accepted { .. }))
    );
    assert_eq!(
        summary.truncated_offers,
        counted(|outcome| matches!(outcome, TransitionOutcome::Truncated)),
        "an offer the fold accepted and the ceiling discarded is reported as such"
    );
    assert_eq!(
        summary.accepted + summary.refused + summary.truncated_offers,
        summary.transitions
    );
    assert!(
        summary.truncated,
        "the summary says the census stopped at its state ceiling"
    );
    assert_eq!(summary.fault_rows.len(), 21);
    for row in FaultRow::ALL {
        let name = reachability::row_name(*row);
        let entry = summary
            .fault_rows
            .get(&name)
            .unwrap_or_else(|| panic!("{name} is missing from the summary"));
        assert!(entry.every_reachable_state_classifies_as_tabled, "{name}");
        assert_eq!(entry.outside_the_fold, reachability::outside_the_fold(*row));
        if entry.outside_the_fold {
            assert_eq!(entry.reachable_states, 0, "{name}");
        }
    }
    assert!(summary.fault_rows["T-FINALIZE"].reachable_states > 0);
    assert_eq!(summary.outcomes.len(), 5, "{:?}", summary.outcomes.keys());
    assert!(summary.actions.len() >= 4, "{:?}", summary.actions.keys());
    assert_eq!(summary.bounds["max_trace"], 48);
    assert_eq!(summary.bounds["max_states"], 20_000);
    assert_eq!(summary.bounds["review_passes"], 1);
    let json = serde_json::to_string_pretty(&summary).expect("serializes");
    assert!(json.contains("\"T-RESUME\"") && json.contains("finalize then refuse"));

    #[derive(serde::Serialize)]
    struct MemberSummary {
        name: String,
        plan_shape: String,
        restricted_generator: bool,
        closed: bool,
        reaches_at_bound: Vec<String>,
        seed_events: usize,
        summary: reachability::CensusSummary,
    }
    #[derive(serde::Serialize)]
    struct FamilySummary {
        bounds: BTreeMap<String, u64>,
        union_reaches: BTreeMap<String, u32>,
        every_bound_reached_over_the_union: bool,
        members: Vec<MemberSummary>,
    }
    let members = family();
    let union_reaches: BTreeMap<String, u32> = reached_dimensions(
        &members
            .iter()
            .map(|member| member.census)
            .collect::<Vec<_>>(),
    )
    .into_iter()
    .map(|(name, reached)| (name.to_owned(), reached))
    .collect();
    let family_summary = FamilySummary {
        bounds: summary.bounds.clone(),
        every_bound_reached_over_the_union: CensusBounds::default()
            .dimensions()
            .iter()
            .all(|(name, bound)| union_reaches[*name] == *bound),
        union_reaches,
        members: members
            .iter()
            .map(|member| MemberSummary {
                name: member.name.to_owned(),
                plan_shape: member.shape.name().to_owned(),
                restricted_generator: member.restricted,
                closed: !member.census.truncated(),
                reaches_at_bound: member
                    .reaches
                    .iter()
                    .map(|name| (*name).to_owned())
                    .collect(),
                seed_events: member.census.states()[0].trace.len(),
                summary: reachability::summarize(member.census, true),
            })
            .collect(),
    };
    assert!(family_summary.every_bound_reached_over_the_union);
    assert!(
        family_summary.members[0].summary.truncated && !family_summary.members[0].closed,
        "the prefix member reports its truncation"
    );
    let seeded: Vec<&MemberSummary> = family_summary
        .members
        .iter()
        .filter(|member| member.restricted_generator)
        .collect();
    assert_eq!(
        seeded
            .iter()
            .map(|member| member.plan_shape.as_str())
            .collect::<BTreeSet<_>>(),
        PlanShape::ALL
            .iter()
            .map(|shape| shape.name())
            .collect::<BTreeSet<_>>(),
        "one seeded member per plan shape in the artifact"
    );
    for member in &seeded {
        assert!(
            !member.summary.truncated && member.closed,
            "{}: the seeded member reports that it closed",
            member.name
        );
        assert!(
            member.summary.states < member.summary.bounds["max_states"] as usize,
            "{}",
            member.name
        );
    }
    let family_json = serde_json::to_string_pretty(&family_summary).expect("serializes");
    for member in &members {
        assert!(
            family_json.contains(&format!("\"{}\"", member.name)),
            "{}",
            member.name
        );
    }
    assert!(family_json.contains("\"plan_shape\": \"join\""));
    if let Ok(path) = crate::util::test_ambient::env_var("UPSTROKE_CENSUS_SUMMARY") {
        crate::workspace_manager::fixture::write_file(
            std::path::Path::new(&path),
            format!("{family_json}\n").as_bytes(),
        );
    }
}
