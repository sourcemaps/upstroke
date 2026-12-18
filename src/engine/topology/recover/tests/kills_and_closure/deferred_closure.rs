#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_run_finished_parked_or_complete_refused_while_deferred_items_exist() {
    use crate::engine::topology::select::Ceiling;
    use crate::topology::events::DerivedOutcome;

    let fixture = Fixture::healthy("closure-deferred-task");
    let harness = harness();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::rate_limiting();
    with_live_run(
        &fixture,
        &harness,
        Ceiling::unlimited(),
        &adapters,
        |run, seams, hooks| {
            let first = run.step(seams, hooks).expect("the outage defers alpha");
            assert!(
                matches!(
                    first,
                    Progress::Settled {
                        accepted: false,
                        spent_attempt: false,
                        ..
                    }
                ),
                "{first:?}"
            );
            let fold = run.fold();
            assert_eq!(fold.task_state(ALPHA), Some(TaskState::Deferred));
            assert!(fold.backoff_pending());
            assert_eq!(fold.derived_outcome(), DerivedOutcome::NotEnding);
            refuses_end(fold, RunOutcome::Complete, None);
            refuses_end(fold, RunOutcome::Parked, None);

            let second = run.step(seams, hooks).expect("the loop sleeps the backoff");
            assert!(
                matches!(second, Progress::Waited { round: 1, .. }),
                "a deferred task with neither a halt nor a budget stop wakes, it does not close: \
                 {second:?}"
            );
            assert!(
                finished_events(&TopologyFold::parse_log(&fixture.log_bytes()).expect("parses"))
                    .is_empty()
            );
        },
    );

    let fixture = Fixture::two_tasks("closure-deferred-candidate");
    plant_stale_verification(&fixture);
    append_events(
        &fixture,
        &[TopologyEventBody::MergeVerificationUnavailable {
            data: crate::topology::events::MergeVerificationUnavailable {
                sequence: crate::topology::events::SequenceId(1),
                cause: crate::topology::events::UnavailableCause::Infrastructure {
                    kind: crate::topology::events::InfrastructureKind::RunnerSpawnFailure,
                },
                outcome: crate::topology::events::UnavailableOutcome::Deferred { defers: 1 },
                reviews: Vec::new(),
            },
        }],
    );
    let fold = replayed(&fixture);
    assert!(
        fold.queue()
            .expect("started")
            .entries()
            .iter()
            .any(|entry| entry.verification_deferred),
        "the candidate is verification-deferred"
    );
    assert!(fold.backoff_pending() && !fold.integration_admissible());
    assert_eq!(fold.derived_outcome(), DerivedOutcome::NotEnding);
    refuses_end(&fold, RunOutcome::Complete, None);
    refuses_end(&fold, RunOutcome::Parked, None);
    let observed = ledger::observe(
        &fold,
        &replayed_with_events(&fixture).1,
        &ledger::PhysicalInventory::default(),
        &ledger::ProcessLocal::default(),
    );
    assert_eq!(
        observed
            .observation(Row::R14)
            .and_then(|observation| observation.part("verification_defers")),
        Some(Fact::Present(1)),
        "R14's verification-defer counter is the candidate's, consumed once here"
    );
}

pub(super) fn run_run_finished_halted_and_budget_exceeded_accepted_with_deferred_items() {
    use crate::engine::topology::select::Ceiling;
    use crate::topology::events::DerivedOutcome;

    let fixture = Fixture::two_tasks("closure-halted-deferred");
    let mut hooks = HarnessTopologyHooks::new(harness());
    let (_, mut handle) = resume_as(&fixture, RESUMER, &runtime_holding_the_record(), &mut hooks)
        .expect("the started run resumes");
    plant_live(
        &fixture,
        &mut handle,
        vec![
            dispatched(),
            attempt_started_in(&fixture, 1),
            attempt_finished(
                1,
                AttemptSettlement::Closed {
                    transition: SettlementTransition::Deferred {
                        defers: 1,
                        reason: "the pool was exhausted".to_owned(),
                    },
                    lease: LeaseDisposition::PredictedReleased,
                },
            ),
            for_task(BETA, "beta", dispatched()),
            for_task(BETA, "beta", attempt_started_in(&fixture, 1)),
            for_task(
                BETA,
                "beta",
                attempt_finished(
                    1,
                    AttemptSettlement::Closed {
                        transition: SettlementTransition::Failed {
                            halts_run: true,
                            reason: "the ladder ran out".to_owned(),
                        },
                        lease: LeaseDisposition::PredictedReleased,
                    },
                ),
            ),
        ],
        &mut hooks,
    );
    {
        let fold = &handle.fold;
        assert_eq!(fold.task_state(ALPHA), Some(TaskState::Deferred));
        assert!(
            fold.backoff_pending(),
            "the deferral is pending in the live epoch: nothing woke it"
        );
        assert_eq!(fold.halted_at(), Some(BETA));
        assert_eq!(
            fold.derived_outcome(),
            DerivedOutcome::Ending(RunOutcome::Halted),
            "a halting settlement yields Halted whatever is deferred"
        );
        accepts_end(fold, RunOutcome::Halted, Some(BETA));
        refuses_end(fold, RunOutcome::Parked, None);
        refuses_end(fold, RunOutcome::Complete, None);
        refuses_end(fold, RunOutcome::BudgetExceeded, None);
    }
    let seams = DriveSeams::default();
    let runner = driven_runner(&seams);
    let driven = drive_handle(&fixture, handle, &seams, 2, &runner, &mut hooks);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Finished {
                outcome: RunOutcome::Halted,
                closed: 0,
                ..
            }))
        ),
        "the loop's first selection, with alpha still deferred, is the halted closure: {:?}",
        driven.progress
    );
    assert!(
        matches!(driven.progress.get(1), Some(Err(error)) if error.to_string().contains("already finished as `halted`")),
        "{:?}",
        driven.progress
    );
    let ends = finished_events(&driven.log);
    assert_eq!(ends.len(), 1);
    assert_eq!(
        (ends[0].outcome.clone(), ends[0].halted_at),
        (RunOutcome::Halted, Some(BETA))
    );
    assert_eq!(
        replayed(&fixture).task_state(ALPHA),
        Some(TaskState::Deferred),
        "the deferral is void with the halted run, not woken by it"
    );

    let fixture = Fixture::two_tasks("closure-budget-deferred");
    let harness = harness();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::rate_limiting();
    with_live_run(
        &fixture,
        &harness,
        Ceiling {
            run_usd: Some(0.2),
            task_usd: None,
        },
        &adapters,
        |run, seams, hooks| {
            let first = run.step(seams, hooks).expect("the outage defers alpha");
            assert!(
                matches!(first, Progress::Settled { key: ALPHA, .. }),
                "{first:?}"
            );
            assert_eq!(run.fold().task_state(ALPHA), Some(TaskState::Deferred));
            let second = run.step(seams, hooks).expect("the ceiling refuses beta");
            assert!(matches!(second, Progress::BudgetExceeded), "{second:?}");
            let fold = run.fold();
            assert!(fold.backoff_pending(), "the deferral is still pending");
            assert_eq!(
                fold.derived_outcome(),
                DerivedOutcome::Ending(RunOutcome::BudgetExceeded),
                "pending backoff never blocks BudgetExceeded once common holds"
            );
            accepts_end(fold, RunOutcome::BudgetExceeded, None);
            refuses_end(fold, RunOutcome::Parked, None);
            refuses_end(fold, RunOutcome::Complete, None);
            let third = run
                .step(seams, hooks)
                .expect("closure ends the run for budget");
            assert!(
                matches!(
                    third,
                    Progress::Finished {
                        outcome: RunOutcome::BudgetExceeded,
                        closed: 0,
                        ..
                    }
                ),
                "{third:?}"
            );
            assert_eq!(
                run.fold().task_state(ALPHA),
                Some(TaskState::Deferred),
                "step (5b) appends nothing for a deferred item: it stays resumably_open"
            );
        },
    );
    let ends = finished_events(&TopologyFold::parse_log(&fixture.log_bytes()).expect("parses"));
    assert_eq!(ends.len(), 1);
    assert_eq!(ends[0].outcome, RunOutcome::BudgetExceeded);

    let fresh = Arc::new(Mutex::new(HookHarness::new()));
    let (_, handle) =
        resume_with_real_refs(&fixture, &fresh).expect("a budget-stopped run resumes");
    assert_eq!(handle.fold.task_state(ALPHA), Some(TaskState::Pending));
    assert!(handle.fold.budget_stop().is_none());

    let fixture = Fixture::two_tasks("closure-halted-verification-deferred");
    let planted = plant_queued_candidate(&fixture);
    let mut hooks = HarnessTopologyHooks::new(Arc::new(Mutex::new(HookHarness::new())));
    let (_, mut handle) = resume_as(&fixture, RESUMER, &runtime_holding_the_record(), &mut hooks)
        .expect("the started run resumes");
    let pin = plant_live_verification_deferral(&fixture, &mut handle, &planted, &mut hooks);
    plant_live(
        &fixture,
        &mut handle,
        vec![
            for_task(BETA, "beta", dispatched()),
            for_task(BETA, "beta", attempt_started_in(&fixture, 1)),
            for_task(
                BETA,
                "beta",
                attempt_finished(
                    1,
                    AttemptSettlement::Closed {
                        transition: SettlementTransition::Failed {
                            halts_run: true,
                            reason: "the ladder ran out".to_owned(),
                        },
                        lease: LeaseDisposition::PredictedReleased,
                    },
                ),
            ),
        ],
        &mut hooks,
    );
    {
        let fold = &handle.fold;
        assert!(
            verification_deferred(fold),
            "the candidate is verification-deferred live"
        );
        assert!(fold.backoff_pending() && fold.halted_at() == Some(BETA));
        assert_eq!(
            fold.derived_outcome(),
            DerivedOutcome::Ending(RunOutcome::Halted),
            "a halting settlement yields Halted with a verification deferred"
        );
        accepts_end(fold, RunOutcome::Halted, Some(BETA));
        refuses_end(fold, RunOutcome::Complete, None);
        refuses_end(fold, RunOutcome::Parked, None);
    }
    let seams = DriveSeams::default();
    let runner = driven_runner(&seams);
    let driven = drive_handle(&fixture, handle, &seams, 2, &runner, &mut hooks);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Finished {
                outcome: RunOutcome::Halted,
                closed: 0,
                ..
            }))
        ),
        "the halted closure finishes over a verification-deferred candidate: {:?}",
        driven.progress
    );
    assert!(
        matches!(driven.progress.get(1), Some(Err(error)) if error.to_string().contains("already finished as `halted`")),
        "{:?}",
        driven.progress
    );
    let ends = finished_events(&driven.log);
    assert_eq!(ends.len(), 1);
    assert_eq!(
        (ends[0].outcome.clone(), ends[0].halted_at),
        (RunOutcome::Halted, Some(BETA))
    );
    assert!(
        verification_deferred(&replayed(&fixture)),
        "the deferral is void with the halted run, not woken by it"
    );
    assert_eq!(
        ref_target(&fixture, planted.candidate.candidate_ref.as_str()).as_deref(),
        Some(planted.commit.as_str()),
        "Halted retains the deferred candidate's candidates ref (R11)"
    );
    assert!(
        ref_target(&fixture, pin.as_str()).is_none(),
        "and finalization's step (iv) pruned its prepared pin, as at every outcome"
    );

    let fixture = Fixture::two_tasks("closure-budget-verification-deferred");
    let planted = plant_queued_candidate(&fixture);
    let mut hooks = HarnessTopologyHooks::new(Arc::new(Mutex::new(HookHarness::new())));
    let (_, mut handle) = resume_as(&fixture, RESUMER, &runtime_holding_the_record(), &mut hooks)
        .expect("the started run resumes");
    let epoch = handle.fold.epoch().expect("the resume opened an epoch").0;
    let pin = plant_live_verification_deferral(&fixture, &mut handle, &planted, &mut hooks);
    plant_live(
        &fixture,
        &mut handle,
        vec![budget_exceeded(epoch)],
        &mut hooks,
    );
    {
        let fold = &handle.fold;
        assert!(verification_deferred(fold) && fold.backoff_pending());
        assert!(fold.budget_stop().is_some());
        assert_eq!(
            fold.derived_outcome(),
            DerivedOutcome::Ending(RunOutcome::BudgetExceeded),
            "a pending verification backoff never blocks BudgetExceeded once common holds"
        );
        accepts_end(fold, RunOutcome::BudgetExceeded, None);
        refuses_end(fold, RunOutcome::Parked, None);
        refuses_end(fold, RunOutcome::Complete, None);
    }
    let seams = DriveSeams::default();
    let runner = driven_runner(&seams);
    let driven = drive_handle(&fixture, handle, &seams, 1, &runner, &mut hooks);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Finished {
                outcome: RunOutcome::BudgetExceeded,
                closed: 0,
                ..
            }))
        ),
        "the budget closure finishes over a verification-deferred candidate: {:?}",
        driven.progress
    );
    let ends = finished_events(&driven.log);
    assert_eq!(ends.len(), 1);
    assert_eq!(ends[0].outcome, RunOutcome::BudgetExceeded);
    assert!(
        verification_deferred(&replayed(&fixture)),
        "step (5b) appends nothing for a deferred candidate: it stays resumably_open"
    );
    assert_eq!(
        ref_target(&fixture, planted.candidate.candidate_ref.as_str()).as_deref(),
        Some(planted.commit.as_str()),
        "BudgetExceeded retains the deferred candidate's candidates ref (R11)"
    );
    assert!(
        ref_target(&fixture, pin.as_str()).is_none(),
        "and its prepared pin is pruned by step (iv)"
    );
    let fresh = Arc::new(Mutex::new(HookHarness::new()));
    let (_, handle) =
        resume_with_real_refs(&fixture, &fresh).expect("a budget-stopped run resumes");
    assert!(
        !verification_deferred(&handle.fold),
        "the resume wakes the deferred candidate"
    );
    assert!(handle.fold.budget_stop().is_none());
}

fn verification_deferred(fold: &TopologyFold) -> bool {
    fold.queue().is_some_and(|queue| {
        queue
            .entries()
            .iter()
            .any(|entry| entry.verification_deferred)
    })
}

fn plant_live_verification_deferral(
    fixture: &Fixture,
    handle: &mut RunHandle,
    planted: &PlantedTransaction,
    hooks: &mut dyn TopologyHooks,
) -> GitRef {
    use crate::workspace_manager::fixture::git;
    let moved = commit_on(
        fixture,
        fixture.base_sha.as_str(),
        "moved.txt",
        "the head moved\n",
        "upstroke: the head moved",
    );
    let proposal = commit_on(
        fixture,
        moved.as_str(),
        "candidate.txt",
        "the candidate edit\n",
        "upstroke: proposal s0",
    );
    let pin = crate::engine::topology::integrate::prepared_pin_ref(
        RUN_ID,
        crate::topology::events::SequenceId(0),
    );
    git(
        &fixture.repo_root,
        &["update-ref", pin.as_str(), proposal.as_str()],
    );
    plant_live(
        fixture,
        handle,
        vec![
            TopologyEventBody::MergeVerificationStarted {
                data: crate::topology::events::MergeVerificationStarted {
                    sequence: crate::topology::events::SequenceId(0),
                    candidate: planted.candidate.clone(),
                    basis: crate::topology::events::VerificationBasis::StaleClean {
                        prepared_ref: pin.clone(),
                    },
                    expected_head: moved,
                    proposed_sha: proposal,
                },
            },
            TopologyEventBody::MergeVerificationUnavailable {
                data: crate::topology::events::MergeVerificationUnavailable {
                    sequence: crate::topology::events::SequenceId(0),
                    cause: crate::topology::events::UnavailableCause::Infrastructure {
                        kind: crate::topology::events::InfrastructureKind::RunnerSpawnFailure,
                    },
                    outcome: crate::topology::events::UnavailableOutcome::Deferred { defers: 1 },
                    reviews: Vec::new(),
                },
            },
        ],
        hooks,
    );
    pin
}
