use super::*;

#[cfg(test)]
mod hostile_replay;
#[cfg(test)]
mod log_round_trip;
#[cfg(test)]
mod outcomes;
#[cfg(test)]
mod repair_registration;
#[cfg(test)]
mod transitions;

fn long_trace() -> Vec<TopologyEvent> {
    let base = sha("base");
    let head = sha("head");
    let proposal = sha("proposal");
    let mut live = started();
    let mut trace = vec![run_started_event()];

    push(&mut live, &mut trace, dispatch(ALPHA, 0, &base));
    let start = attempt_started(&live, ALPHA, 0, 1, 0);
    push(&mut live, &mut trace, start);
    push(
        &mut live,
        &mut trace,
        settle(
            ALPHA,
            0,
            1,
            AttemptSettlement::Retained {
                retained_session: SessionId("sess-ÜNI-0042".to_owned()),
                retained_incarnation: Epoch(0),
            },
        ),
    );
    let resumed = ev(TopologyEventBody::AttemptStarted {
        data: AttemptStarted4 {
            key: ALPHA,
            generation: GenerationId(0),
            attempt: AttemptNumber(2),
            rung: 0,
            binding: frozen_binding(&live, ALPHA, 0),
            pool: None,
            resume_session: Some(SessionId("sess-ÜNI-0042".to_owned())),
            materialization_observed: None,
        },
    });
    push(&mut live, &mut trace, resumed);
    push(
        &mut live,
        &mut trace,
        candidate_prepared_at(ALPHA, 0, 2, &base),
    );
    push(&mut live, &mut trace, candidate_created(ALPHA, 0));
    push(
        &mut live,
        &mut trace,
        fast_publication(ALPHA, 0, 0, &base, vec![ALPHA]),
    );
    push(&mut live, &mut trace, merged(ALPHA, 0, 0, vec![ALPHA]));

    push(&mut live, &mut trace, dispatch(ZETA, 0, &base));
    let start = attempt_started(&live, ZETA, 0, 1, 0);
    push(&mut live, &mut trace, start);
    push(&mut live, &mut trace, candidate_prepared(ZETA, 0, &base));
    push(&mut live, &mut trace, candidate_created(ZETA, 0));
    push(
        &mut live,
        &mut trace,
        verification_started(ZETA, 0, 1, &head, &proposal),
    );
    push(
        &mut live,
        &mut trace,
        unavailable_event(1, outage(), UnavailableOutcome::Deferred { defers: 1 }),
    );
    push(
        &mut live,
        &mut trace,
        ev(TopologyEventBody::DeferWaitElapsed {
            data: DeferWaitElapsed4 {
                waited_ms: 30_000,
                round: 1,
            },
        }),
    );
    push(
        &mut live,
        &mut trace,
        verification_started(ZETA, 0, 2, &head, &proposal),
    );
    let mut repair = repair_spawn(TaskKey(3), ZETA, ZETA);
    repair.entry.deps = vec![ALPHA];
    repair.entry.display_deps = vec![TaskId::from("alpha")];
    push(
        &mut live,
        &mut trace,
        ev(TopologyEventBody::MergeRejected {
            data: Box::new(MergeRejected {
                sequence: SequenceId(2),
                candidate: candidate_of(ZETA, 0),
                rejecting_head: head.clone(),
                disposition: RejectionDisposition::CodeRejected {
                    verification: verification_record(Verdict::Rejected),
                },
                repair,
                lease_effect: RejectionLeaseEffect::CreatesLineage {
                    root: ZETA,
                    paths: region(MID),
                },
            }),
        }),
    );
    push(&mut live, &mut trace, budget_exceeded(0, Some(MID)));
    push(&mut live, &mut trace, resume(container_runner()));

    assert!(
        trace.len() >= 20,
        "the trace has to exercise more than a path"
    );
    trace
}

fn settled_trace() -> Vec<TopologyEvent> {
    let base = sha("base");
    let head = sha("head");
    let proposal = sha("proposal");
    let mut live = started();
    let mut trace = vec![run_started_event()];

    push(&mut live, &mut trace, dispatch(ZETA, 0, &base));
    let start = attempt_started(&live, ZETA, 0, 1, 0);
    push(&mut live, &mut trace, start);
    push(
        &mut live,
        &mut trace,
        ev(TopologyEventBody::AttemptCharged {
            data: AttemptCharged {
                key: ZETA,
                generation: GenerationId(0),
                attempt: AttemptNumber(1),
                cost_usd: Some(0.625),
                reviews: vec![review_pass("primary", ReviewPassOutcome::Failed)],
            },
        }),
    );
    push(
        &mut live,
        &mut trace,
        ev(TopologyEventBody::AttemptInterrupted {
            data: AttemptInterrupted4 {
                key: ZETA,
                generation: GenerationId(0),
                attempt: AttemptNumber(1),
                lease: LeaseDisposition::PredictedReleased,
                detail: "  the coordinator died  ".to_owned(),
            },
        }),
    );
    push(&mut live, &mut trace, dispatch(ZETA, 1, &base));
    push(
        &mut live,
        &mut trace,
        ev(TopologyEventBody::GenerationClosed {
            data: GenerationClosed {
                key: ZETA,
                generation: GenerationId(1),
                reason: GenerationCloseReason::WorktreeMissing,
                lease: LeaseDisposition::PredictedReleased,
            },
        }),
    );

    push(&mut live, &mut trace, dispatch(ALPHA, 0, &base));
    let start = attempt_started(&live, ALPHA, 0, 1, 0);
    push(&mut live, &mut trace, start);
    push(&mut live, &mut trace, candidate_prepared(ALPHA, 0, &base));
    push(&mut live, &mut trace, candidate_created(ALPHA, 0));
    push(
        &mut live,
        &mut trace,
        fast_publication(ALPHA, 0, 0, &base, vec![ALPHA]),
    );
    push(&mut live, &mut trace, merged(ALPHA, 0, 0, vec![ALPHA]));
    push(
        &mut live,
        &mut trace,
        spawn_event(repair_spawn(TaskKey(3), ALPHA, ALPHA)),
    );

    push(&mut live, &mut trace, dispatch(ZETA, 2, &base));
    let start = attempt_started(&live, ZETA, 2, 1, 0);
    push(&mut live, &mut trace, start);
    push(&mut live, &mut trace, candidate_prepared(ZETA, 2, &base));
    push(&mut live, &mut trace, candidate_created(ZETA, 2));
    push(
        &mut live,
        &mut trace,
        verification_started(ZETA, 2, 1, &head, &proposal),
    );
    push(
        &mut live,
        &mut trace,
        ev(TopologyEventBody::MergeVerificationCharged {
            data: MergeVerificationCharged {
                sequence: SequenceId(1),
                reviews: vec![review_pass("integration", ReviewPassOutcome::Passed)],
            },
        }),
    );
    push(
        &mut live,
        &mut trace,
        ev(TopologyEventBody::MergeVerificationInterrupted {
            data: MergeVerificationInterrupted {
                sequence: SequenceId(1),
                detail: "  the coordinator died  ".to_owned(),
            },
        }),
    );

    push(&mut live, &mut trace, raised("q-park-Ünicode", MID));
    push(
        &mut live,
        &mut trace,
        answered(
            MID,
            "q-park-Ünicode",
            Answer4::Answered {
                option_index: 2,
                binding_override: None,
            },
        ),
    );
    trace
}

fn finished_trace() -> Vec<TopologyEvent> {
    let mut live = started();
    let mut trace = vec![run_started_event()];
    let base = sha("base");
    let spec = live
        .registry()
        .and_then(|registry| registry.get(MID))
        .map(|entry| entry.spec.clone())
        .expect("MID is registered");
    push(
        &mut live,
        &mut trace,
        ev(TopologyEventBody::PlanAmended {
            data: PlanAmended {
                amendment: AmendmentId("amend-mid-body".to_owned()),
                author: AmendmentAuthor::Human {
                    via: "  upstroke amend  ".to_owned(),
                },
                basis: "  MID's body named the wrong Ünicode module  ".to_owned(),
                ops: vec![AmendOp::EditSpec {
                    key: MID,
                    title: spec.title,
                    body: format!("{}\nAmended: the module is the Ünicode one.", spec.body),
                    acceptance: spec.acceptance,
                    path_hints: spec.path_hints,
                }],
            },
        }),
    );
    for (key, sequence) in [(ALPHA, 0), (ZETA, 1), (MID, 2)] {
        push(&mut live, &mut trace, dispatch(key, 0, &base));
        let start = attempt_started(&live, key, 0, 1, 0);
        push(&mut live, &mut trace, start);
        push(&mut live, &mut trace, candidate_prepared(key, 0, &base));
        push(&mut live, &mut trace, candidate_created(key, 0));
        push(
            &mut live,
            &mut trace,
            fast_publication(key, 0, sequence, &base, vec![key]),
        );
        push(&mut live, &mut trace, merged(key, 0, sequence, vec![key]));
    }
    push(
        &mut live,
        &mut trace,
        run_finished(RunOutcome::Complete, None),
    );
    trace
}

#[test]
fn the_derived_outcome_is_total_over_the_crossed_fold_state() {
    outcomes::run_the_derived_outcome_is_total_over_the_crossed_fold_state();
}

#[test]
fn pending_backoff_blocks_parked_and_complete_and_never_blocks_halted_or_budget() {
    outcomes::run_pending_backoff_blocks_parked_and_complete_and_never_blocks_halted_or_budget();
}

#[test]
fn a_run_ends_at_the_outcome_its_state_implies_or_not_at_all() {
    outcomes::run_a_run_ends_at_the_outcome_its_state_implies_or_not_at_all();
}

#[test]
fn a_finished_run_is_continued_only_by_the_resume_its_outcome_allows() {
    outcomes::run_a_finished_run_is_continued_only_by_the_resume_its_outcome_allows();
}

#[test]
fn an_attributed_design_defect_folds_to_no_derived_state() {
    transitions::run_an_attributed_design_defect_folds_to_no_derived_state();
}

#[test]
fn a_poisoned_fold_refuses_every_transition() {
    transitions::run_a_poisoned_fold_refuses_every_transition();
}

#[test]
fn a_committed_line_that_is_not_an_event_is_a_rewritten_log() {
    log_round_trip::run_a_committed_line_that_is_not_an_event_is_a_rewritten_log();
}

#[test]
fn live_and_replay_reach_the_same_state_over_a_long_trace() {
    log_round_trip::run_live_and_replay_reach_the_same_state_over_a_long_trace();
}

#[test]
fn every_guarded_event_is_refused_the_same_way_live_and_on_a_hostile_replay() {
    hostile_replay::run_every_guarded_event_is_refused_the_same_way_live_and_on_a_hostile_replay();
}

#[test]
fn a_delta_carries_the_exact_event_it_was_checked_against() {
    transitions::run_a_delta_carries_the_exact_event_it_was_checked_against();
}

#[test]
fn a_refused_transition_changes_nothing() {
    transitions::run_a_refused_transition_changes_nothing();
}

#[test]
fn the_registry_digest_does_not_widen_when_a_repair_is_registered() {
    repair_registration::run_the_registry_digest_does_not_widen_when_a_repair_is_registered();
}
