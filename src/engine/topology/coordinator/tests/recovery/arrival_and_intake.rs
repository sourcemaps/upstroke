#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_a_stop_answers_a_request_its_intake_still_buffers() {
    bounded("the run with a stopped verification", || {
        let tasks = [
            WideTask::independent("alpha"),
            WideTask::independent("beta"),
        ];
        let armed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut wide = Wide::started_with(
            "coordinator-stop-buffered",
            &tasks,
            3,
            WidePlans::default(),
            holding(&tasks, &[]),
        );
        wide.env.answers = std::sync::Arc::new(DecliningOnceArmed(std::sync::Arc::clone(&armed)));
        let runner = std::sync::Arc::clone(&wide.env.runner);
        let mut planted: Option<Vec<TopologyEventBody>> = None;
        let mut scheduler = Scheduler::scripted(
            &runner,
            Box::new(move |view: &Quiescent<'_>| {
                if count(view.run.events(), "task_merged") == 0 {
                    return released(view, |invocation| attempt_key(invocation) == Some(0));
                }
                let verifying = view
                    .live
                    .iter()
                    .any(|(_, identity)| matches!(identity, Identity::Verification { .. }));
                if verifying && planted.is_none() {
                    let source = view
                        .run
                        .fold()
                        .transaction()
                        .map(|open| open.candidate.clone())
                        .expect("beta's candidate is being verified");
                    planted = Some(sibling_parked_on(view.run, TaskKey(1), source));
                }
                if let Some(events) = planted.as_mut() {
                    if !events.is_empty() {
                        return Some(Release::Append(Box::new(events.remove(0))));
                    }
                    armed.store(true, std::sync::atomic::Ordering::SeqCst);
                }
                released(view, |invocation| attempt_key(invocation) == Some(1)).or_else(|| {
                    released(view, |invocation| {
                        matches!(invocation, InvocationId::Sequence { .. })
                    })
                })
            }),
        );
        let progress = drive(&mut wide, Some(&mut scheduler))
            .expect("the decline fails beta's lineage and the run goes on to its end");
        drop(scheduler);
        assert_eq!(outcome_of(&progress), RunOutcome::Complete);
        let events = wide.env.durable_events();
        assert_eq!(
            terminals_of(&events, SequenceId(1)),
            vec!["merge_verification_interrupted"],
            "the stopped verification has exactly one terminal: {:?}",
            kinds_of(&events)
        );
        assert!(
            !wide.env.runner.ran().iter().any(
                |ran| matches!(ran.invocation, InvocationId::Sequence { role, .. }
                    if role != crate::runner::invocation::SequenceRole::Gate(0))
            ),
            "the verification's review, requested before the decline and applied after it, \
             never started: {:?}",
            wide.env.runner.endings()
        );
        assert!(wide.run.invocations_balance(), "{:?}", wide.run.warnings());
        replay_equals_live(&wide);
    });
}

pub(super) fn run_a_halt_after_the_verifications_result_arrived_interrupts_it_and_publishes_nothing()
 {
    let mut wide = halting_on_gamma("coordinator-halt-after-arrival");
    let polls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    wide.env.answers = std::sync::Arc::new(DecliningAtPoll(std::sync::Arc::clone(&polls)));
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let run_id = wide.run.fold().started().expect("started").run_id.clone();
    let manager = wide.env.fixture.manager.clone();
    let mut last_released: Option<(SequenceId, Option<String>)> = None;
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(|view: &Quiescent<'_>| {
            if !view.run.fold().questions_open() {
                return released(view, |invocation| attempt_key(invocation) == Some(2));
            }
            if count(view.run.events(), "task_merged") == 0 {
                return released(view, |invocation| attempt_key(invocation) == Some(0));
            }
            let Some(open) = view.run.fold().transaction() else {
                return released(view, |invocation| attempt_key(invocation) == Some(1));
            };
            let last = released(view, |invocation| {
                matches!(
                    invocation,
                    InvocationId::Sequence {
                        role: crate::runner::invocation::SequenceRole::ReviewPass(0),
                        ..
                    }
                )
            })?;
            assert_eq!(
                view.live.len(),
                1,
                "the verification is the only live pipeline: {:?}",
                view.live
            );
            assert!(last_released.is_none(), "its last process is released once");
            let pin = crate::engine::topology::integrate::prepared_pin_ref(&run_id, open.sequence);
            last_released = Some((
                open.sequence,
                manager
                    .direct_ref_target(pin.as_str())
                    .expect("the pin is readable"),
            ));
            polls.store(2, std::sync::atomic::Ordering::SeqCst);
            Some(last)
        }),
    );
    let (progress, watching) = drive_watching(&mut wide, &mut scheduler);
    drop(scheduler);
    let progress = progress.expect("the halted run closes and ends");
    assert_eq!(outcome_of(&progress), RunOutcome::Halted);
    let (sequence, pinned) = last_released.expect("the verification's last process was released");
    assert!(
        pinned.is_some(),
        "the verification held its pin while it ran"
    );

    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    let halted = position(&kinds, "question_answered", 0);
    assert_eq!(
        &kinds[halted..],
        &[
            "question_answered",
            "merge_verification_charged",
            "merge_verification_interrupted",
            "run_finished"
        ],
        "the verification whose result had arrived is settled interrupted by the closure, \
         never prepared: {kinds:?}"
    );
    assert!(
        !events.iter().any(|event| matches!(&event.body,
            TopologyEventBody::MergePrepared { data } if data.sequence == sequence)
            || matches!(&event.body,
                TopologyEventBody::TaskMerged { data } if data.sequence == sequence)),
        "halting never publishes unverified work: {kinds:?}"
    );
    assert!(
        events.iter().any(|event| matches!(&event.body,
            TopologyEventBody::MergeVerificationInterrupted { data }
                if data.sequence == sequence && data.detail.contains("halted"))),
        "{kinds:?}"
    );
    assert_eq!(
        wide.run.discarded(),
        0,
        "the verification's result was accepted before the halt was ingested, not \
         discarded as a cancelled pipeline's: {:?}",
        wide.run.warnings()
    );
    let verification_endings: Vec<_> = wide
        .env
        .runner
        .endings()
        .into_iter()
        .filter(|(invocation, _)| matches!(invocation, InvocationId::Sequence { .. }))
        .collect();
    assert!(
        !verification_endings.is_empty()
            && verification_endings.iter().all(|(_, ending)| {
                *ending == crate::engine::topology::scaffold::Ending::Completed
            }),
        "every process of the verification ran to its end before the halt: \
         {verification_endings:?}"
    );
    let pin = crate::engine::topology::integrate::prepared_pin_ref(&run_id, sequence);
    assert_eq!(
        manager
            .direct_ref_target(pin.as_str())
            .expect("the pin is readable"),
        None,
        "the prepared pin was deleted expected-old"
    );
    let at_end = watching.intents_when("run_finished");
    assert!(
        !at_end
            .iter()
            .any(|slot| matches!(slot, crate::workspace_manager::Slot::Staging { .. }))
            && snapshot_names(at_end).is_empty(),
        "before `run_finished` the closure had removed the staging and this sequence's \
         snapshots: {at_end:?}"
    );
    assert!(wide.run.fold().transaction().is_none());
    assert!(wide.run.invocations_balance(), "{:?}", wide.run.warnings());
    assert_eq!(wide.run.broker_duplicates(), 0);
    replay_equals_live(&wide);
}

pub(super) fn run_a_decline_that_cancels_the_open_verification_goes_on_to_integrate_the_queued_candidate()
 {
    let tasks = [
        WideTask::independent("alpha"),
        WideTask::independent("beta"),
        WideTask::independent("gamma"),
        WideTask::independent("delta"),
    ];
    let armed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut wide = Wide::started_with(
        "coordinator-declined-with-queued",
        &tasks,
        3,
        WidePlans::default(),
        holding(&tasks, &[]),
    );
    wide.env.answers = std::sync::Arc::new(DecliningOnceArmed(std::sync::Arc::clone(&armed)));
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut planted: Option<Vec<TopologyEventBody>> = None;
    let mut at_decline: Option<(SequenceId, bool)> = None;
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(|view: &Quiescent<'_>| {
            if count(view.run.events(), "task_merged") == 0 {
                return released(view, |invocation| attempt_key(invocation) == Some(0));
            }
            if at_decline.is_some() {
                return None;
            }
            let Some(open) = view.run.fold().transaction() else {
                return released(view, |invocation| attempt_key(invocation) == Some(1));
            };
            let queued = view
                .run
                .fold()
                .queue()
                .is_some_and(|queue| queue.holds_task(TaskKey(2)));
            if !queued {
                return released(view, |invocation| attempt_key(invocation) == Some(2));
            }
            let events = planted.get_or_insert_with(|| {
                sibling_parked_on(view.run, TaskKey(1), open.candidate.clone())
            });
            if !events.is_empty() {
                return Some(Release::Append(Box::new(events.remove(0))));
            }
            let gate = SequenceIdentities::new(open.sequence).gate(0, 0);
            at_decline = Some((open.sequence, view.invoking.contains(&gate)));
            armed.store(true, std::sync::atomic::Ordering::SeqCst);
            released(view, |invocation| worker(invocation) == Some(TaskKey(3)))
        }),
    );
    let progress = drive(&mut wide, Some(&mut scheduler))
        .expect("the decline fails beta's lineage and the run goes on to its end");
    drop(scheduler);
    let (first, gate_held) = at_decline.expect("the decline was armed");
    assert!(
        gate_held,
        "the verification's gate was held when the decline was armed"
    );
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    let decline = position(&kinds, "question_answered", 0);
    let queued_before = events.iter().take(decline).any(|event| {
        matches!(&event.body,
            TopologyEventBody::TaskCandidateCreated { data } if data.candidate.key == TaskKey(2))
    });
    assert!(
        queued_before,
        "gamma's candidate was queued before the decline: {kinds:?}"
    );
    let after = events.get(decline..).unwrap_or_default();
    let terminal = cancelled_terminal_after(&events, decline, first, LINEAGE_CANCELLED);
    let gamma = after
        .iter()
        .find_map(|event| match &event.body {
            TopologyEventBody::MergePrepared { data } if data.key == TaskKey(2) => {
                Some(data.sequence)
            }
            _ => None,
        })
        .expect("gamma's queued candidate was integrated after the decline");
    assert!(
        after.iter().any(|event| matches!(&event.body,
            TopologyEventBody::TaskMerged { data } if data.sequence == gamma)),
        "{kinds:?}"
    );
    let gamma_prepared = events
        .iter()
        .position(|event| {
            matches!(&event.body,
            TopologyEventBody::MergePrepared { data } if data.sequence == gamma)
        })
        .expect("gamma's publication is in the log");
    assert!(
        terminal < gamma_prepared,
        "sequence 1's terminal precedes gamma's `merge_prepared`: {kinds:?}"
    );
    let gate = SequenceIdentities::new(first).gate(0, 0);
    assert!(
        wide.env
            .runner
            .endings()
            .contains(&(gate, crate::engine::topology::scaffold::Ending::Cancelled)),
        "the verification's gate, held when the decline was ingested, was cancelled: {:?}",
        wide.env.runner.endings()
    );
    assert!(
        wide.run.warnings().iter().any(|warning| {
            warning.contains("was cancelled: a decline, or a failed settlement, failed its lineage")
        }),
        "{:?}",
        wide.run.warnings()
    );
    assert_eq!(
        count(&events, "task_merged"),
        3,
        "alpha, gamma and delta merge; beta's lineage failed: {kinds:?}"
    );
    assert!(wide.run.invocations_balance(), "{:?}", wide.run.warnings());
    replay_equals_live(&wide);
}

pub(super) fn run_a_late_passing_result_of_a_cancelled_verification_is_discarded_and_nothing_is_published()
 {
    let tasks = three();
    let mut wide = Wide::started_with(
        "coordinator-cancelled-late-pass",
        &tasks,
        3,
        WidePlans::default(),
        holding(&tasks, &[]),
    );
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut scheduler = cancelling(&runner, sibling_parked_and_declined_on, |view| {
        released(view, |invocation| {
            matches!(invocation, InvocationId::Sequence { .. })
        })
        .or_else(|| released(view, |invocation| attempt_key(invocation) == Some(2)))
    });
    let progress = drive(&mut wide, Some(&mut scheduler))
        .expect("the decline fails beta's lineage and the run goes on to its end");
    drop(scheduler);
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    let gate = SequenceIdentities::new(SequenceId(1)).gate(0, 0);
    assert!(
        wide.env
            .runner
            .endings()
            .contains(&(gate, crate::engine::topology::scaffold::Ending::Completed)),
        "the verification's gate, held at the decline, was released after it to pass: {:?}",
        wide.env.runner.endings()
    );
    assert!(
        !events.iter().any(|event| {
            matches!(&event.body,
                TopologyEventBody::MergePrepared { data } if data.sequence == SequenceId(1))
                || matches!(&event.body,
                    TopologyEventBody::TaskMerged { data } if data.sequence == SequenceId(1))
        }),
        "nothing is published for the cancelled verification: {kinds:?}"
    );
    cancelled_terminal_after(
        &events,
        position(&kinds, "question_answered", 0),
        SequenceId(1),
        LINEAGE_CANCELLED,
    );
    assert!(
        wide.run.discarded() >= 1
            && wide
                .run
                .warnings()
                .iter()
                .any(|warning| warning.contains("its late result will be discarded")),
        "the late result was discarded: {:?}",
        wide.run.warnings()
    );
    assert_eq!(count(&events, "task_merged"), 2, "{kinds:?}");
    assert!(wide.run.invocations_balance(), "{:?}", wide.run.warnings());
    replay_equals_live(&wide);
}

pub(super) fn run_a_result_that_arrived_before_the_decline_is_dropped_and_its_verification_settles_interrupted()
 {
    let tasks = three();
    let armed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut wide = Wide::started_with(
        "coordinator-cancelled-after-arrival",
        &tasks,
        3,
        WidePlans::default(),
        holding(&tasks, &[]),
    );
    wide.env.answers = std::sync::Arc::new(DecliningOnceArmed(std::sync::Arc::clone(&armed)));
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut planted: Option<Vec<TopologyEventBody>> = None;
    let mut arrived_beside_a_snapshot = false;
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(|view: &Quiescent<'_>| {
            if count(view.run.events(), "task_merged") == 0 {
                return released(view, |invocation| attempt_key(invocation) == Some(0));
            }
            let Some(open) = view.run.fold().transaction() else {
                return released(view, |invocation| attempt_key(invocation) == Some(1));
            };
            let verifying = view
                .live
                .iter()
                .any(|(_, identity)| matches!(identity, Identity::Verification { .. }));
            let gamma_gating = view.invoking.iter().any(|invocation| {
                attempt_key(invocation) == Some(2)
                    && matches!(role_of(invocation), Some(AttemptRole::Gate(_)))
            });
            if verifying {
                if !gamma_gating {
                    return released(view, |invocation| worker(invocation) == Some(TaskKey(2)));
                }
                return released(view, |invocation| {
                    matches!(invocation, InvocationId::Sequence { .. })
                });
            }
            if planted.is_none() {
                arrived_beside_a_snapshot = gamma_gating;
                planted = Some(sibling_parked_on(
                    view.run,
                    TaskKey(1),
                    open.candidate.clone(),
                ));
            }
            if let Some(events) = planted.as_mut() {
                if !events.is_empty() {
                    return Some(Release::Append(Box::new(events.remove(0))));
                }
            }
            armed.store(true, std::sync::atomic::Ordering::SeqCst);
            released(view, |invocation| attempt_key(invocation) == Some(2))
        }),
    );
    let progress = drive(&mut wide, Some(&mut scheduler))
        .expect("the decline fails beta's lineage and the run goes on to its end");
    drop(scheduler);
    assert!(
        arrived_beside_a_snapshot,
        "the verification's result arrived while gamma's gate held its snapshot"
    );
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    assert!(
        !events.iter().any(|event| {
            matches!(&event.body,
                TopologyEventBody::MergePrepared { data } if data.sequence == SequenceId(1))
        }),
        "the arrived result is dropped, never prepared: {kinds:?}"
    );
    cancelled_terminal_after(
        &events,
        position(&kinds, "question_answered", 0),
        SequenceId(1),
        LINEAGE_CANCELLED,
    );
    assert_eq!(
        terminals_of(&events, SequenceId(1)),
        vec!["merge_verification_interrupted"],
        "{kinds:?}"
    );
    recorded_before_its_terminal(
        &events,
        position(&kinds, "question_answered", 0),
        SequenceId(1),
        LINEAGE_CANCELLED,
    );
    assert!(wide.run.invocations_balance(), "{:?}", wide.run.warnings());
    replay_equals_live(&wide);
}
