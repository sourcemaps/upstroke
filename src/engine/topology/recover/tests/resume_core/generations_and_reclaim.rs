#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;

pub(super) fn resume_clears_budget_stop_and_wakes_deferred() {
    let fixture = Fixture::build(
        "budget-stop",
        Damage {
            extra: vec![
                dispatched(),
                attempt_started(1),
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
                budget_exceeded(0),
            ],
            ..Damage::default()
        },
    );

    let before = replayed(&fixture);
    assert!(
        before.budget_stop().is_some(),
        "the fixture must carry a stop, or this test proves nothing"
    );
    assert_eq!(
        before.task_state(ALPHA),
        Some(TaskState::Deferred),
        "and a deferred task"
    );

    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let (result, _) = resume(&fixture, &harness, &given);
    let recovered = result.expect("a budget-stopped run resumes");

    assert!(recovered.resumed.budget_stop_cleared);
    assert_eq!(
        recovered.resumed.epoch, 1,
        "the resume opens the next epoch"
    );
    let after = replayed(&fixture);
    assert!(
        after.budget_stop().is_none(),
        "the stop belongs to the epoch that hit the old ceiling"
    );
    assert_eq!(
        after.task_state(ALPHA),
        Some(TaskState::Pending),
        "and every Deferred task is woken by the resume"
    );
}

pub(super) fn steps_d_and_e_reach_every_generation_not_the_first() {
    const BETA: TaskKey = TaskKey(1);

    let fixture = Fixture::build(
        "loops-reach-every",
        Damage {
            two_tasks: true,
            extra: vec![
                dispatched(),
                attempt_started(1),
                attempt_finished(
                    1,
                    AttemptSettlement::Retained {
                        retained_session: SessionId("alpha-session".to_owned()),
                        retained_incarnation: Epoch(0),
                    },
                ),
                for_task(BETA, "beta", dispatched()),
                for_task(BETA, "beta", attempt_started(1)),
                for_task(
                    BETA,
                    "beta",
                    attempt_finished(
                        1,
                        AttemptSettlement::Retained {
                            retained_session: SessionId("beta-session".to_owned()),
                            retained_incarnation: Epoch(0),
                        },
                    ),
                ),
            ],
            ..Damage::default()
        },
    );

    let before = replayed(&fixture);
    assert!(
        before.ready_retry(ALPHA) && before.ready_retry(BETA),
        "both tasks must be retryable before the resume, or a `.take(1)` would \
         pass this test by accident"
    );

    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let (result, _) = resume(&fixture, &harness, &given);
    let recovered = result.expect("a run with two retained sessions resumes");

    assert_eq!(
        recovered.retained_closed, 2,
        "step (e) closed {} of two retained generations — a loop that stops at \
         the first leaves the rest holding their entitlements for the whole run",
        recovered.retained_closed
    );

    let after = replayed(&fixture);
    for (key, name) in [(ALPHA, "alpha"), (BETA, "beta")] {
        assert!(
            !after.ready_retry(key),
            "{name}'s retained generation survived the resume"
        );
    }
    assert_replays_twice_equal(&fixture, "loops-reach-every");
}

/// `T-ATTEMPT.resume_action`: "the task worktree scrubbed with force". Step
/// (d) closes the interrupted attempt's generation; the worktree that
/// generation owned (R9) goes with the close.
pub(super) fn an_interrupted_attempts_worktree_and_intent_are_reclaimed_by_recovery() {
    let fixture = Fixture::build(
        "interrupted-worktree-reclaimed",
        Damage {
            open_generation: true,
            extra: vec![attempt_started(1)],
            ..Damage::default()
        },
    );
    let worktree = plant_task_worktree(&fixture, ALPHA, fixture.base_sha.as_str());
    let slot = crate::engine::topology::dispatch::task_slot(ALPHA, GEN);
    assert!(
        worktree.exists()
            && fixture
                .manager()
                .intents()
                .expect("intents")
                .contains(&slot),
        "the dead incarnation left the in-flight attempt's worktree and intent"
    );

    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let (result, _) = resume(&fixture, &harness, &given);
    let recovered = result.expect("a run with an in-flight attempt resumes");
    assert_eq!(
        recovered.interrupted, 1,
        "(d) settles the attempt interrupted"
    );
    assert_eq!(
        replayed(&fixture).task_state(ALPHA),
        Some(TaskState::Pending),
        "and the task returns to Pending for a fresh generation"
    );
    assert!(
        !worktree.exists()
            && !fixture
                .manager()
                .intents()
                .expect("intents")
                .contains(&slot),
        "the closed generation's worktree and intent are reclaimed (worktree={}, intent={})",
        worktree.exists(),
        fixture
            .manager()
            .intents()
            .expect("intents")
            .contains(&slot)
    );
}

/// PR #249's adequacy review, finding 4's second half. Recovery stops right
/// after its closing append is durable — `attempt_interrupted` for an
/// in-flight attempt, `generation_closed` for a retained generation — and
/// before the scrub. The next recovery finds the generation already `Closed`,
/// so neither (d) nor (e) selects it: the reclaim has to be derived from the
/// durable closed state itself, or the checkout and intent outlive every
/// later resume ([`reclaim_closed_generations`]).
fn a_reclaim_the_closing_recovery_never_reached_is_finished_by_the_next(retained: bool) {
    let fixture = Fixture::build(
        if retained {
            "retained-close-then-death"
        } else {
            "interrupted-close-then-death"
        },
        Damage {
            two_tasks: true,
            ..Damage::default()
        },
    );
    let (rejection, repair) = plant_rejected_repair(&fixture);
    let worktree = plant_repair_worktree(&fixture, repair, rejection.rejecting_head.as_str());
    let slot = crate::engine::topology::dispatch::task_slot(repair, GEN);
    let mut planted = vec![
        repair_dispatched(&rejection, repair, GEN),
        repair_attempt_started(repair, 1),
    ];
    if retained {
        planted.push(for_task(
            repair,
            "repair",
            attempt_finished(1, retained_by_the_creator("retained-session")),
        ));
    }
    append_events(&fixture, &planted);
    let has_intent = || {
        fixture
            .manager()
            .intents()
            .expect("intents")
            .contains(&slot)
    };
    assert!(worktree.exists() && has_intent());
    let expected = if retained {
        "generation_closed"
    } else {
        "attempt_interrupted"
    };

    // The first recovery: its closing append returns an error at `Synced`,
    // so the close is durable and nothing after the append runs.
    let first = harness();
    first
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .arm(
            EffectSiteId::Event(EventSite::Append),
            SubEffectPoint::Synced,
            InjectionMode::ErrorReturn,
        )
        .expect("Event.Append has a Synced point");
    let mut first_hooks = HarnessTopologyHooks::new(Arc::clone(&first));
    let Err(error) = resume_as(
        &fixture,
        RESUMER,
        &runtime_holding_the_record(),
        &mut first_hooks,
    ) else {
        panic!("the first recovery stops at its durable close append");
    };
    assert!(
        error.to_string().contains(expected),
        "the interruption is the {expected} append: {error}"
    );
    let closed = replayed(&fixture);
    assert!(
        matches!(
            closed
                .task(repair)
                .expect("the repair")
                .generations
                .first()
                .expect("its generation")
                .class,
            crate::topology::fold::GenerationClass::Closed
        ),
        "the close is durable"
    );
    assert!(
        worktree.exists() && has_intent(),
        "and the interruption precedes the scrub"
    );

    // The next recovery has nothing in flight and nothing retained to close,
    // and reclaims the closed generation's checkout and intent all the same.
    let removes = |harness: &Arc<Mutex<HookHarness>>| {
        harness
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .count(
                EffectSiteId::Worktree(WorktreeSite::Remove),
                HookPhase::After,
            )
    };
    let second = harness();
    let mut second_hooks = HarnessTopologyHooks::new(Arc::clone(&second));
    let (recovered, handle) = resume_as(
        &fixture,
        RESUMER,
        &runtime_holding_the_record(),
        &mut second_hooks,
    )
    .expect("the next recovery resumes");
    assert_eq!(recovered.interrupted, 0, "(d) closes nothing");
    assert_eq!(recovered.retained_closed, 0, "(e) closes nothing");
    drop(handle);
    assert!(
        !worktree.exists() && !has_intent(),
        "{expected}: a durable close whose scrub never ran is reclaimed by the next recovery \
         from the closed state (worktree={}, intent={})",
        worktree.exists(),
        has_intent()
    );

    assert!(
        removes(&second) >= 1,
        "the reclaim went through `Worktree.Remove`, as every scrub does"
    );

    // A third recovery finds nothing left to reclaim — not the closed
    // generation's checkout and nothing else — so the reclaim was complete.
    // (The second also finished the promotions the interrupted first never
    // reached, step (f), which is why its removals are not counted exactly.)
    let third = harness();
    let mut third_hooks = HarnessTopologyHooks::new(Arc::clone(&third));
    let (_, handle) = resume_as(
        &fixture,
        "01KZTCCCCCCCCCCCCCCCCCCCCC",
        &runtime_holding_the_record(),
        &mut third_hooks,
    )
    .expect("another complete resume");
    drop(handle);
    assert_eq!(
        removes(&third),
        0,
        "after the reclaim a further recovery removes no worktree at all"
    );
    assert!(!worktree.exists() && !has_intent());
}

pub(super) fn an_interrupted_attempts_reclaim_the_closing_recovery_never_reached_is_finished_by_the_next()
 {
    a_reclaim_the_closing_recovery_never_reached_is_finished_by_the_next(false);
}

pub(super) fn a_retained_generations_reclaim_the_closing_recovery_never_reached_is_finished_by_the_next()
 {
    a_reclaim_the_closing_recovery_never_reached_is_finished_by_the_next(true);
}

pub(super) fn retry_refused_after_resume() {
    let fixture = Fixture::build(
        "retained-retry",
        Damage {
            extra: vec![
                dispatched(),
                attempt_started(1),
                attempt_finished(
                    1,
                    AttemptSettlement::Retained {
                        retained_session: SessionId("session-of-the-dead-incarnation".to_owned()),
                        retained_incarnation: Epoch(0),
                    },
                ),
            ],
            ..Damage::default()
        },
    );

    let before = replayed(&fixture);
    assert!(
        before.ready_retry(ALPHA),
        "before the resume the retained generation is retryable, or this test proves nothing"
    );

    let retained_worktree = plant_task_worktree(&fixture, ALPHA, fixture.base_sha.as_str());
    let retained_slot = crate::engine::topology::dispatch::task_slot(ALPHA, GEN);

    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let (result, _) = resume(&fixture, &harness, &given);
    let recovered = result.expect("a run with a retained session resumes");

    assert_eq!(
        recovered.retained_closed, 1,
        "step (e) closes every RetainedIdle generation"
    );
    let after = replayed(&fixture);
    assert!(
        !after.ready_retry(ALPHA),
        "the retained session is gone, so there is no same-session retry to take"
    );
    assert!(
        !retained_worktree.exists()
            && !fixture
                .manager()
                .intents()
                .expect("intents")
                .contains(&retained_slot),
        "an ordinary generation (e) closes is reclaimed like a repair's: the class, not \
         the instance the review walked (worktree={}, intent={})",
        retained_worktree.exists(),
        fixture
            .manager()
            .intents()
            .expect("intents")
            .contains(&retained_slot)
    );
    let refused = after
        .plan_transition(&event(attempt_started(2)))
        .expect_err("a retry into a closed generation is refused");
    assert!(
        format!("{refused}").contains("generation"),
        "the refusal is about the generation: {refused}"
    );
    assert_replays_twice_equal(&fixture, "retained-retry");
}

/// Rows 9 and 10 of Gate 5's audit, `Worktree.Verify` before and after: the retry row's prefix
/// built as a crash leaves it. A stepping incarnation has always resumed once (the creator never
/// steps), so the run is resumed first — the creator's marker removed, the execution root and the
/// integration ref created, `run_resumed` durable, the handle released — and only then does the
/// dead incarnation's work go in: the dispatch at the recorded base, the attempt, and its
/// settlement retained for that incarnation's epoch, with the attempt's worktree standing at the
/// base and the worker's edit staged in it (R9). The next resume closes the retained generation
/// at step (e), reclaims the worktree and its intent through their own funnels, verifies nothing
/// and repairs nothing else, and its first step runs a fresh generation to an accepted attempt.
pub(super) fn a_retained_generation_left_by_a_dead_incarnation_is_closed_by_the_next_resume_and_its_worktree_reclaimed()
 {
    use crate::topology::events::GenerationCloseReason;
    use crate::topology::fold::GenerationClass;
    use crate::workspace_manager::fixture::{git, git_out, write_file};

    let tag = "retained-idle-exact";
    let fixture = Fixture::healthy(tag);
    let marker = fixture.public().join(rundir::MARKER);
    {
        let (_, handle) = resume_as(
            &fixture,
            RESUMER,
            &runtime_holding_the_record(),
            &mut HarnessTopologyHooks::new(harness()),
        )
        .expect("the run's first resume");
        drop(handle);
    }
    assert!(
        !marker.exists() && fixture.manager().execution_root().is_dir(),
        "{tag}: the first resume removed the creator's marker and created the execution root"
    );
    let epoch = replayed(&fixture)
        .epoch()
        .expect("a resumed run has an epoch");
    assert_eq!(
        epoch,
        Epoch(1),
        "{tag}: one resume, so the retaining incarnation is epoch 1"
    );
    let planted = durable_kinds(&fixture).len();

    append_events(
        &fixture,
        &[
            dispatched_at(&fixture.base_sha),
            attempt_started(1),
            attempt_finished(
                1,
                AttemptSettlement::Retained {
                    retained_session: SessionId("session-of-the-dead-incarnation".to_owned()),
                    retained_incarnation: epoch,
                },
            ),
        ],
    );
    let retained_worktree = plant_task_worktree(&fixture, ALPHA, fixture.base_sha.as_str());
    write_file(
        &retained_worktree.join("worker.txt"),
        b"the worker's edit\n",
    );
    git(&retained_worktree, &["add", "--", "worker.txt"]);
    let edit = git(&retained_worktree, &["hash-object", "worker.txt"]);
    let retained_slot = crate::engine::topology::dispatch::task_slot(ALPHA, GEN);
    let manager = fixture.manager();
    assert!(
        replayed(&fixture).ready_retry(ALPHA),
        "{tag}: the retained generation is retryable by the incarnation that retained it, or the \
         close below closes nothing"
    );
    assert!(
        retained_worktree.is_dir()
            && registered_with_git(&manager, &retained_worktree)
            && manager.intents().expect("intents").contains(&retained_slot),
        "{tag}: the dead incarnation left the retained generation's worktree, registered with \
         Git, and its intent"
    );
    assert!(
        !crate::workspace_manager::unreachable_objects(&fixture.repo_root)
            .expect("fsck")
            .contains(&edit),
        "{tag}: R9: the retained worktree's index keeps the staged edit reachable"
    );
    assert!(
        !rundir::is_running(&fixture.public()),
        "{tag}: no process holds the run"
    );

    let observed = harness();
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&observed));
    let (recovered, handle) = resume_as(
        &fixture,
        "01KZTCCCCCCCCCCCCCCCCCCCCC",
        &runtime_holding_the_record(),
        &mut hooks,
    )
    .expect("the next incarnation resumes");
    assert_eq!(
        recovered.retained_closed, 1,
        "{tag}: step (e) closes the retained generation"
    );
    assert_eq!(recovered.interrupted, 0, "{tag}: nothing is in flight");
    assert_eq!(
        kinds_after(&fixture, planted),
        vec![
            "task_dispatched",
            "attempt_started",
            "attempt_finished",
            "generation_closed",
            "run_resumed",
        ],
        "{tag}: the close is appended by the recovery, before its `run_resumed`"
    );
    let closed = TopologyFold::parse_log(&fixture.log_bytes())
        .expect("parses")
        .into_iter()
        .find_map(|event| match event.body {
            TopologyEventBody::GenerationClosed { data } if data.key == ALPHA => Some(data),
            _ => None,
        })
        .expect("the generation is closed");
    assert_eq!(
        closed.reason,
        GenerationCloseReason::ResumeDiscardsRetainedSession,
        "{tag}: the session died with its incarnation"
    );
    let after = replayed(&fixture);
    assert!(
        !after.ready_retry(ALPHA),
        "{tag}: the retained session is gone, so there is no retry to verify a worktree for"
    );
    assert_eq!(
        after
            .task(ALPHA)
            .and_then(|task| task.generations.first())
            .map(|generation| generation.class.clone()),
        Some(GenerationClass::Closed),
        "{tag}"
    );
    assert!(
        !retained_worktree.exists()
            && !registered_with_git(&manager, &retained_worktree)
            && !manager.intents().expect("intents").contains(&retained_slot),
        "{tag}: the closed generation's worktree is reclaimed with the close, its Git \
         registration and its intent with it"
    );
    assert!(
        crate::workspace_manager::unreachable_objects(&fixture.repo_root)
            .expect("fsck")
            .contains(&edit)
            && git_out(&fixture.repo_root, &["cat-file", "-e", &edit])
                .status
                .success(),
        "{tag}: R27: the scrub released the staged edit to Git, neither adopted nor deleted"
    );
    {
        let seen = observed.lock().unwrap_or_else(PoisonError::into_inner);
        for phase in [HookPhase::Before, HookPhase::After] {
            assert!(
                seen.observed(EffectSiteId::Worktree(WorktreeSite::Remove), phase)
                    && seen.observed(EffectSiteId::Worktree(WorktreeSite::RemoveIntent), phase),
                "{tag}: the reclaim went through the worktree's own funnels ({phase})"
            );
        }
        assert!(
            !seen.observed(
                EffectSiteId::Worktree(WorktreeSite::Verify),
                HookPhase::Before
            ),
            "{tag}: the resume verifies nothing: a retained generation is closed, never retried"
        );
        assert_eq!(
            seen.count(
                EffectSiteId::RunDir(RunDirSite::RemoveMarker),
                HookPhase::Before
            ),
            0,
            "{tag}: the prefix carries no marker for the resume to remove"
        );
        assert_eq!(
            seen.count(
                EffectSiteId::Worktree(WorktreeSite::CreateExecutionRoot),
                HookPhase::Before
            ),
            0,
            "{tag}: nor a missing execution root to recreate"
        );
    }
    assert_replays_twice_equal(&fixture, tag);

    let runner = RecordingRunner::editing();
    let driven = drive_handle(
        &fixture,
        handle,
        &DriveSeams::default(),
        1,
        &runner,
        &mut hooks,
    );
    drop(hooks);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Settled {
                key: ALPHA,
                accepted: true,
                ..
            }))
        ),
        "{tag}: the next generation's attempt is accepted: {:?}",
        driven
            .progress
            .iter()
            .map(progress_shape)
            .collect::<Vec<_>>()
    );
    assert_eq!(
        kinds_after(&fixture, planted),
        vec![
            "task_dispatched",
            "attempt_started",
            "attempt_finished",
            "generation_closed",
            "run_resumed",
            "task_dispatched",
            "attempt_started",
            "candidate_prepared",
            "task_candidate_created",
        ],
        "{tag}: the close, then a fresh generation's whole attempt"
    );
    assert_eq!(
        repair_dispatches(&driven.log, ALPHA)
            .iter()
            .map(|dispatched| dispatched.generation)
            .collect::<Vec<_>>(),
        vec![GEN, GenerationId(1)],
        "{tag}: a closed generation is never retried; the task opens its next one"
    );
    assert_replays_twice_equal(&fixture, &format!("{tag}: after the next step"));
}
