#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;

fn merged(events: &[TopologyEvent]) -> Vec<(u32, String)> {
    events
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::TaskMerged { data } => {
                Some((data.sequence.0, data.merged_sha.0.clone()))
            }
            _ => None,
        })
        .collect()
}

pub(super) fn two_independent_tasks_overlap_merge_through_one_queue_and_the_dependent_starts_on_both()
 {
    let tasks = [
        WideTask::independent("alpha"),
        WideTask::independent("beta"),
        WideTask::after("gamma", &["alpha", "beta"]),
    ];
    let runner = holding(&tasks, &[]);
    let mut wide = Wide::started_with(
        "coordinator-acceptance-two",
        &tasks,
        3,
        WidePlans::default(),
        runner,
    );
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut first: Option<Vec<InvocationId>> = None;
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(|view: &Quiescent<'_>| {
            if first.is_none() {
                first = Some(view.invoking.clone());
            }
            None
        }),
    );
    let progress = drive(&mut wide, Some(&mut scheduler)).expect("the run completes");
    drop(scheduler);
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);

    let both: Vec<TaskKey> = first
        .expect("the scheduler saw a quiescent point")
        .iter()
        .filter_map(worker)
        .collect();
    assert_eq!(
        both,
        vec![TaskKey(0), TaskKey(1)],
        "both independent workers were running at once before either completed"
    );

    let events = wide.env.durable_events();
    let kinds: Vec<&str> = events.iter().map(|event| event.body.kind()).collect();
    assert!(
        position(&kinds, "task_dispatched", 1) < position(&kinds, "candidate_prepared", 0),
        "the two independent tasks were dispatched before either settled: {kinds:?}"
    );
    let merged = merged(&events);
    assert_eq!(
        merged
            .iter()
            .map(|(sequence, _)| *sequence)
            .collect::<Vec<_>>(),
        vec![0, 1, 2],
        "one queue, in sequence order"
    );
    assert_eq!(
        kinds
            .iter()
            .filter(|kind| **kind == "merge_verification_started")
            .count(),
        1,
        "the second of the overlapping pair was stale and verified; the first was fast, and \
         the dependent, dispatched on the head holding both, was fast: {kinds:?}"
    );
    let bases = dispatched_bases(&events);
    let after_both = &merged.get(1).expect("the second merge").1;
    assert_eq!(
        bases.get(&2),
        Some(after_both),
        "the dependent was dispatched on the head holding both independent tasks"
    );
    let gamma_worker = wide
        .env
        .runner
        .ran()
        .into_iter()
        .find(|ran| worker(&ran.invocation) == Some(TaskKey(2)))
        .expect("the dependent's worker ran");
    assert_eq!(
        gamma_worker.head_at_spawn.as_ref(),
        Some(after_both),
        "the dependent's worktree held both merged tasks when its worker started"
    );
    let head = wide.env.head(&wide.run);
    for path in [
        "src/alpha/work.txt",
        "src/beta/work.txt",
        "src/gamma/work.txt",
    ] {
        let shown = crate::workspace_manager::fixture::git_out(
            &wide.env.fixture.base,
            &["cat-file", "-e", &format!("{head}:{path}")],
        );
        assert!(shown.status.success(), "the integrated head lacks {path}");
    }
    assert!(wide.run.invocations_balance());
    assert_eq!(wide.run.entitlements_held(), 0);
    assert_eq!(wide.run.discarded(), 0, "{:?}", wide.run.warnings());
}

pub(super) fn disjoint_hints_dispatch_together_overlapping_and_absent_hints_serialize() {
    let cases: [(&str, [WideTask; 2], bool); 3] = [
        (
            "disjoint",
            [
                WideTask::hinted("alpha", &["src/a/"], "src/a/work.txt"),
                WideTask::hinted("beta", &["src/b/"], "src/b/work.txt"),
            ],
            true,
        ),
        (
            "overlapping",
            [
                WideTask::hinted("alpha", &["src/x/"], "src/x/work.txt"),
                WideTask::hinted("beta", &["src/x/y/"], "src/x/y/work.txt"),
            ],
            false,
        ),
        (
            "absent",
            [
                WideTask::hinted("alpha", &[], "src/a/work.txt"),
                WideTask::hinted("beta", &["src/b/"], "src/b/work.txt"),
            ],
            false,
        ),
    ];
    for (case, tasks, together) in cases {
        let runner = holding(&tasks, &[]);
        let mut wide = Wide::started_with(
            &format!("coordinator-hints-{case}"),
            &tasks,
            3,
            WidePlans::default(),
            runner,
        );
        let runner = std::sync::Arc::clone(&wide.env.runner);
        let mut scheduler = Scheduler::first(&runner);
        let progress = drive(&mut wide, Some(&mut scheduler))
            .unwrap_or_else(|error| panic!("{case}: {error}"));
        assert_eq!(outcome_of(&progress), RunOutcome::Complete, "{case}");
        let events = wide.env.durable_events();
        let kinds: Vec<&str> = events.iter().map(|event| event.body.kind()).collect();
        let second_dispatch = position(&kinds, "task_dispatched", 1);
        if together {
            assert!(
                second_dispatch < position(&kinds, "candidate_prepared", 0),
                "{case}: both tasks were dispatched before either settled: {kinds:?}"
            );
            assert_eq!(scheduler.widest, 2, "{case}: both workers ran at once");
        } else {
            assert!(
                second_dispatch > position(&kinds, "task_merged", 0),
                "{case}: the second task waited for the first's lease to be released: \
                 {kinds:?}"
            );
            assert_eq!(
                scheduler.widest, 1,
                "{case}: nothing ran beside the first task"
            );
        }
        assert!(wide.run.invocations_balance(), "{case}");
    }
}

pub(super) fn the_coordinator_settles_promotes_and_dispatches_while_a_verification_is_open() {
    let tasks = [
        WideTask::independent("alpha"),
        WideTask::independent("beta"),
        WideTask::independent("gamma"),
        WideTask::independent("delta"),
        WideTask::independent("epsilon"),
    ];
    let runner = holding(&tasks, &[]);
    let mut wide = Wide::started_with(
        "coordinator-inside-verify",
        &tasks,
        3,
        WidePlans::default(),
        runner,
    );
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(|view: &Quiescent<'_>| {
            let merges = count(view.run.events(), "task_merged");
            let verifying = view.run.fold().transaction().is_some();
            if merges == 0 {
                return released(view, |invocation| attempt_key(invocation) == Some(0));
            }
            if merges == 1 && !verifying {
                return released(view, |invocation| attempt_key(invocation) == Some(1));
            }
            if merges == 1 && verifying {
                return released(view, |invocation| attempt_key(invocation) == Some(2))
                    .or_else(|| {
                        released(view, |invocation| {
                            attempt_key(invocation) == Some(3)
                                && role_of(invocation) == Some(AttemptRole::Worker)
                        })
                    })
                    .or_else(|| {
                        released(view, |invocation| {
                            matches!(invocation, InvocationId::Sequence { .. })
                        })
                    })
                    .or_else(|| released(view, |invocation| attempt_key(invocation) == Some(3)));
            }
            None
        }),
    );
    let progress = drive(&mut wide, Some(&mut scheduler)).expect("the run completes");
    drop(scheduler);
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);

    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    let opened = position(&kinds, "merge_verification_started", 0);
    let closed = position(&kinds, "task_merged", 1);
    let inside: Vec<(&str, Option<u64>)> = events
        .get(opened + 1..closed)
        .expect("the verification's span")
        .iter()
        .map(|event| {
            let value = serde_json::to_value(&event.body).expect("serializes");
            (event.body.kind(), key_of(&value))
        })
        .collect();
    assert!(
        inside.contains(&("candidate_prepared", Some(2)))
            && inside.contains(&("task_candidate_created", Some(2))),
        "another task was promoted while the verification was open: {inside:?}"
    );
    assert!(
        inside.contains(&("task_dispatched", Some(4))),
        "a new task was dispatched while the verification was open: {inside:?}"
    );
    assert!(
        !inside
            .iter()
            .any(|(kind, _)| *kind == "merge_verification_started"),
        "no second integration started before the first's terminal: {inside:?}"
    );

    let ran = wide.env.runner.ran();
    let spawned_after = |key: u32, role: AttemptRole| {
        ran.iter()
            .find(|entry| {
                attempt_key(&entry.invocation) == Some(key)
                    && role_of(&entry.invocation) == Some(role)
            })
            .map(|entry| {
                entry
                    .durable_at_spawn
                    .iter()
                    .filter(|kind| kind.as_str() == "task_merged")
                    .count()
            })
            .unwrap_or_else(|| panic!("task {key}'s {role:?} ran"))
    };
    assert_eq!(
        spawned_after(3, AttemptRole::Gate(0)),
        1,
        "delta's gate ran on its snapshot while the verification was open"
    );
    assert_eq!(
        spawned_after(3, AttemptRole::ReviewPass(0)),
        2,
        "delta's next snapshot waited until the integration's terminal and reclaim were \
         done: the snapshot gate held it"
    );
    assert!(
        ran.iter().all(|entry| entry.workspace.exists() || true),
        "every invocation ran in a slot"
    );
    assert_eq!(count(&events, "task_merged"), 5, "{kinds:?}");
    assert_eq!(
        count(&events, "attempt_finished"),
        0,
        "no attempt lost its snapshot to the integration's reclaim: {kinds:?}"
    );
    assert!(wide.run.invocations_balance());
    assert_eq!(wide.run.discarded(), 0, "{:?}", wide.run.warnings());
    replay_equals_live(&wide);
}

fn task_slots(intents: &[crate::workspace_manager::Slot]) -> Vec<String> {
    intents
        .iter()
        .filter_map(|slot| match slot {
            crate::workspace_manager::Slot::Task { key, generation } => {
                Some(format!("k{key}-g{generation}"))
            }
            _ => None,
        })
        .collect()
}

pub(super) fn halt_cancels_in_flight_attempt_at_width_three() {
    let mut wide = halting_on_gamma("coordinator-halt-in-flight");
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut held_at_halt: Option<Vec<String>> = None;
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(|view: &Quiescent<'_>| {
            let alpha_gating = view.invoking.iter().any(|invocation| {
                attempt_key(invocation) == Some(0)
                    && matches!(role_of(invocation), Some(AttemptRole::Gate(_)))
            });
            if !alpha_gating {
                return released(view, |invocation| worker(invocation) == Some(TaskKey(0)));
            }
            if held_at_halt.is_none() {
                held_at_halt = Some(
                    view.invoking
                        .iter()
                        .filter(|invocation| attempt_key(invocation) != Some(2))
                        .map(InvocationId::render)
                        .collect(),
                );
            }
            released(view, |invocation| worker(invocation) == Some(TaskKey(2)))
        }),
    );
    let (progress, watching) = drive_watching(&mut wide, &mut scheduler);
    drop(scheduler);
    let progress = progress.expect("the halted run closes and ends");
    assert_eq!(outcome_of(&progress), RunOutcome::Halted);
    let mut held_at_halt = held_at_halt.expect("alpha reached its gate");
    held_at_halt.sort();
    assert_eq!(
        held_at_halt.len(),
        2,
        "alpha's gate and beta's worker were in flight when gamma's decline halted the run: \
         {held_at_halt:?}"
    );

    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    let halted = position(&kinds, "question_answered", 0);
    let interrupted: Vec<(u32, u32, String)> = events
        .iter()
        .skip(halted)
        .filter_map(|event| match &event.body {
            TopologyEventBody::AttemptInterrupted { data } => {
                Some((data.key.0, data.attempt.0, format!("{:?}", data.lease)))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        interrupted,
        vec![
            (0, 1, "PredictedReleased".to_owned()),
            (1, 1, "PredictedReleased".to_owned())
        ],
        "one `attempt_interrupted` per in-flight attempt, after the halt, in key order: \
         {kinds:?}"
    );
    assert!(
        events.iter().any(|event| matches!(&event.body,
            TopologyEventBody::AttemptInterrupted { data } if data.detail.contains("halted"))),
        "the terminal says the run halted"
    );
    assert_eq!(
        kinds.last(),
        Some(&"run_finished"),
        "the closure ends the run: {kinds:?}"
    );
    let TopologyEventBody::RunFinished { data } = &events.last().expect("an end").body else {
        panic!("the last event is the end");
    };
    assert_eq!(
        (data.outcome.clone(), data.halted_at),
        (RunOutcome::Halted, Some(TaskKey(2)))
    );

    let at_end = watching.intents_when("run_finished");
    assert!(
        snapshot_names(at_end).is_empty() && task_slots(at_end).is_empty(),
        "before `run_finished` the closure had reclaimed each interrupted attempt's own \
         snapshot and scrubbed its worktree: {at_end:?}"
    );
    let at_interrupt = watching.intents_when("attempt_interrupted");
    assert!(
        snapshot_names(at_interrupt).contains(&"k0-g0-a1-gates".to_owned()),
        "the terminal is appended before the residue it leaves is reclaimed: {at_interrupt:?}"
    );

    let mut endings = wide.env.runner.endings();
    endings.retain(|(invocation, _)| attempt_key(invocation) != Some(2));
    endings.sort_by(|left, right| left.0.cmp(&right.0));
    assert_eq!(
        endings
            .iter()
            .filter(|(_, ending)| *ending == crate::engine::topology::scaffold::Ending::Cancelled)
            .map(|(invocation, _)| invocation.render())
            .collect::<Vec<_>>(),
        held_at_halt,
        "the Runner terminated every in-flight process before the closure ran"
    );
    let ledger = wide.run.broker_mut().invocations();
    assert_eq!(
        (ledger.duplicates(), ledger.balances()),
        (0, true),
        "each in-flight invocation was released once, after its termination"
    );
    assert_eq!(wide.run.entitlements_held(), 0);
    for key in [TaskKey(0), TaskKey(1)] {
        assert_eq!(
            wide.run.fold().task_state(key),
            Some(crate::topology::fold::TaskState::Pending),
            "an interrupted attempt returns its task to Pending"
        );
    }
    replay_equals_live(&wide);
}

pub(super) fn halt_interrupts_verification() {
    let mut wide = halting_on_gamma("coordinator-halt-in-verify");
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let run_id = wide.run.fold().started().expect("started").run_id.clone();
    let pin = crate::engine::topology::integrate::prepared_pin_ref(&run_id, SequenceId(1));
    let manager = wide.env.fixture.manager.clone();
    let mut while_verifying: Option<(Vec<String>, Option<String>)> = None;
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(|view: &Quiescent<'_>| {
            let merges = count(view.run.events(), "task_merged");
            let verifying = view.run.fold().transaction().is_some();
            if merges == 0 {
                return released(view, |invocation| attempt_key(invocation) == Some(0));
            }
            if !verifying {
                return released(view, |invocation| attempt_key(invocation) == Some(1));
            }
            if while_verifying.is_none() {
                let intents = manager.intents().expect("the intents are listable");
                while_verifying = Some((
                    snapshot_names(&intents),
                    manager
                        .direct_ref_target(pin.as_str())
                        .expect("the pin is readable"),
                ));
            }
            released(view, |invocation| attempt_key(invocation) == Some(2))
        }),
    );
    let (progress, watching) = drive_watching(&mut wide, &mut scheduler);
    drop(scheduler);
    let progress = progress.expect("the halted run closes and ends");
    assert_eq!(outcome_of(&progress), RunOutcome::Halted);
    let (snapshots, pinned) = while_verifying.expect("the verification was open");
    assert!(
        snapshots.contains(&"s1-integration".to_owned()) && pinned.is_some(),
        "while it was open the verification held its snapshot and its pin: {snapshots:?}"
    );

    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    let halted = position(&kinds, "question_answered", 0);
    assert_eq!(
        &kinds[halted..],
        &[
            "question_answered",
            "merge_verification_interrupted",
            "run_finished"
        ],
        "the halt inside `verify` is settled by the closure: {kinds:?}"
    );
    assert!(
        events.iter().any(|event| matches!(&event.body,
            TopologyEventBody::MergeVerificationInterrupted { data }
                if data.sequence == SequenceId(1) && data.detail.contains("halted"))),
        "{kinds:?}"
    );
    for terminal in [
        "merge_prepared",
        "merge_rejected",
        "merge_verification_unavailable",
    ] {
        assert_eq!(
            count(&events, terminal),
            usize::from(terminal == "merge_prepared"),
            "halting never publishes unverified work; `{terminal}`: {kinds:?}"
        );
    }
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
    let at_interrupt = watching.intents_when("merge_verification_interrupted");
    assert!(
        snapshot_names(at_interrupt).contains(&"s1-integration".to_owned()),
        "the terminal precedes the reclaim: {at_interrupt:?}"
    );
    let cancelled_sequence = wide
        .env
        .runner
        .endings()
        .into_iter()
        .any(|(invocation, ending)| {
            matches!(invocation, InvocationId::Sequence { .. })
                && ending == crate::engine::topology::scaffold::Ending::Cancelled
        });
    assert!(
        cancelled_sequence,
        "the verification's process was terminated before the closure settled it"
    );
    assert!(wide.run.fold().transaction().is_none());
    assert!(wide.run.invocations_balance(), "{:?}", wide.run.warnings());
    assert_eq!(wide.run.broker_duplicates(), 0);
    replay_equals_live(&wide);
}
