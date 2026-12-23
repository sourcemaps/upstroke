#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

fn gamma_or_the_verification(view: &Quiescent<'_>) -> Option<Release> {
    released(view, |invocation| attempt_key(invocation) == Some(2)).or_else(|| {
        released(view, |invocation| {
            matches!(invocation, InvocationId::Sequence { .. })
        })
    })
}

fn open_generations(fold: &TopologyFold) -> usize {
    let tasks = fold.registry().map_or(0, |registry| registry.len());
    (0..tasks)
        .filter_map(|index| u32::try_from(index).ok())
        .filter_map(|index| fold.task(TaskKey(index)))
        .filter(|task| {
            task.generations.iter().any(|generation| {
                matches!(
                    generation.class,
                    crate::topology::fold::GenerationClass::OpenNoAttempt
                        | crate::topology::fold::GenerationClass::InFlight { .. }
                        | crate::topology::fold::GenerationClass::Promoting
                )
            })
        })
        .count()
}

struct CancelSeen {
    kind: &'static str,
    sequence: Option<SequenceId>,
    pinned: bool,
    staging: bool,
    snapshots: Vec<String>,
    merge_held: usize,
    pipeline_held: usize,
    open_generations: usize,
}

struct CancelWatch {
    inner: crate::engine::topology::seams::HarnessTopologyHooks,
    manager: crate::workspace_manager::WorkspaceManager,
    pin: String,
    staging: crate::workspace_manager::Slot,
    seen: Vec<CancelSeen>,
}

impl CancelWatch {
    fn over(wide: &Wide, sequence: SequenceId) -> Self {
        let run_id = wide.run.fold().started().expect("started").run_id.clone();
        Self {
            inner: wide.env.hooks(),
            manager: wide.env.fixture.manager.clone(),
            pin: crate::engine::topology::integrate::prepared_pin_ref(&run_id, sequence)
                .as_str()
                .to_owned(),
            staging: crate::engine::topology::integrate::staging_slot(sequence),
            seen: Vec::new(),
        }
    }
}

impl TopologyHooks for CancelWatch {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        self.inner.effects()
    }

    fn rundir(&mut self) -> &mut dyn crate::rundir::RunDirHooks {
        self.inner.rundir()
    }

    fn events(&mut self) -> &mut dyn crate::events::log::EventHooks {
        self.inner.events()
    }

    fn container(&mut self) -> &mut dyn crate::runner::container::ContainerHooks {
        self.inner.container()
    }

    fn spawn(&mut self) -> &mut dyn crate::agent::proc::SpawnHooks {
        self.inner.spawn()
    }

    fn folded(&mut self, fold: &TopologyFold, events: &[TopologyEvent]) {
        self.inner.folded(fold, events);
        let Some(last) = events.last() else {
            return;
        };
        let intents = self.manager.intents().expect("the intents are listable");
        self.seen.push(CancelSeen {
            kind: last.body.kind(),
            sequence: sequence_named(last),
            pinned: self
                .manager
                .direct_ref_target(&self.pin)
                .expect("the pin is readable")
                .is_some(),
            staging: intents.contains(&self.staging),
            snapshots: snapshot_names(&intents),
            merge_held: Entitlements::of(fold).merge_held(),
            pipeline_held: fold.pipeline_held(),
            open_generations: open_generations(fold),
        });
    }
}

pub(super) fn run_a_cancelled_verification_is_settled_interrupted_before_its_residue_is_reclaimed()
{
    let tasks = three();
    let armed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut wide = Wide::started_with(
        "coordinator-cancelled-reclaimed",
        &tasks,
        3,
        WidePlans::default(),
        holding(&tasks, &[]),
    );
    wide.env.answers = std::sync::Arc::new(DecliningOnceArmed(std::sync::Arc::clone(&armed)));
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut scheduler = cancelling(&runner, sibling_parked_on, move |view| {
        armed.store(true, std::sync::atomic::Ordering::SeqCst);
        gamma_or_the_verification(view)
    });
    let mut watch = CancelWatch::over(&wide, SequenceId(1));
    let pipelines = wide.env.pipelines();
    let progress = wide.run.run_concurrently(
        &wide.env.seams(),
        &pipelines,
        &mut watch,
        Some(&mut scheduler),
    );
    drop(scheduler);
    let progress =
        progress.expect("the decline fails beta's lineage and the run goes on to its end");
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);

    let seen = &watch.seen;
    let folded: Vec<&str> = seen.iter().map(|state| state.kind).collect();
    let decline = position(&folded, "question_answered", 0);
    let terminal = seen
        .iter()
        .position(|state| {
            state.kind == "merge_verification_interrupted" && state.sequence == Some(SequenceId(1))
        })
        .unwrap_or_else(|| panic!("sequence 1 was settled interrupted: {folded:?}"));
    assert!(decline < terminal, "{folded:?}");
    for state in &seen[decline..terminal] {
        assert_eq!(
            (state.merge_held, state.pipeline_held),
            (1, state.open_generations + 1),
            "after `{}`, between the decline and the terminal, the cancelled verification \
             holds the merge entitlement and one pipeline entitlement: {folded:?}",
            state.kind
        );
    }
    let settled = &seen[terminal];
    assert!(
        settled.pinned
            && settled.staging
            && settled.snapshots.contains(&"s1-integration".to_owned()),
        "the terminal is appended while the pin, the staging worktree and its intent, and \
         the snapshots are still present, so before they are reclaimed: {:?}",
        settled.snapshots
    );
    assert_eq!(
        (settled.merge_held, settled.pipeline_held),
        (0, settled.open_generations),
        "the terminal releases both of the transaction's entitlements"
    );
    for state in &seen[terminal + 1..] {
        assert!(
            !state.pinned
                && !state.staging
                && !state.snapshots.contains(&"s1-integration".to_owned()),
            "the pin, the staging worktree and the snapshots are reclaimed right after the \
             terminal, before `{}`: {folded:?}",
            state.kind
        );
    }
    assert!(
        seen[terminal + 1..]
            .iter()
            .any(|state| state.kind == "merge_verification_started")
            && folded.last() == Some(&"run_finished"),
        "a later integration and the run's end follow the reclaim: {folded:?}"
    );

    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    cancelled_terminal_after(
        &events,
        position(&kinds, "question_answered", 0),
        SequenceId(1),
        LINEAGE_CANCELLED,
    );
    let report: crate::engine::topology::report::TopologyReport = serde_json::from_slice(
        &std::fs::read(wide.env.paths.public.join("report.json")).expect("the report"),
    )
    .expect("the report parses");
    let row = report
        .integration_ledger
        .iter()
        .find(|row| row.sequence == 1)
        .expect("sequence 1 has a ledger row");
    assert_eq!(
        (row.terminal.as_str(), row.review_cost_usd),
        ("merge_verification_interrupted", None),
        "the ledger counts the cancelled verification's one terminal, with unknown spend"
    );
    let rendered = report.render();
    assert!(
        rendered.lines().any(|line| {
            line.trim_start().starts_with("s1 ")
                && line.contains("merge_verification_interrupted")
                && line.ends_with("cost ? (unknown))")
        }),
        "{rendered}"
    );
    assert!(wide.run.invocations_balance(), "{:?}", wide.run.warnings());
    replay_equals_live(&wide);
}

pub(super) fn run_a_failed_sibling_settlement_settles_the_verification_its_lineage_had_started_interrupted()
 {
    let tasks = three();
    let mut wide = Wide::started_with(
        "coordinator-cancelled-by-failure",
        &tasks,
        3,
        WidePlans::default(),
        holding(&tasks, &[]),
    );
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut scheduler = cancelling(&runner, sibling_failed_on, gamma_or_the_verification);
    let progress = drive(&mut wide, Some(&mut scheduler))
        .expect("the failed settlement fails beta's lineage and the run goes on to its end");
    drop(scheduler);
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    let carrier = events
        .iter()
        .position(|event| {
            matches!(&event.body, TopologyEventBody::AttemptFinished { data }
            if data.key == TaskKey(3)
                && matches!(data.settlement,
                    crate::topology::events::AttemptSettlement::Closed {
                        transition: crate::topology::events::SettlementTransition::Failed { .. },
                        ..
                    }))
        })
        .unwrap_or_else(|| panic!("the sibling's failed settlement was appended: {kinds:?}"));
    cancelled_terminal_after(&events, carrier, SequenceId(1), LINEAGE_CANCELLED);
    assert_eq!(
        terminals_of(&events, SequenceId(1)),
        vec!["merge_verification_interrupted"],
        "{kinds:?}"
    );
    for key in [TaskKey(1), TaskKey(3)] {
        assert_eq!(
            wide.run.fold().task_state(key),
            Some(crate::topology::fold::TaskState::Failed)
        );
    }
    assert_eq!(
        count(&events, "task_merged"),
        2,
        "alpha and gamma merge; beta's lineage failed: {kinds:?}"
    );
    assert!(wide.run.invocations_balance(), "{:?}", wide.run.warnings());
    replay_equals_live(&wide);
}

pub(super) fn run_a_halting_decline_settles_the_cancelled_verification_in_closure_before_run_finished()
 {
    let plants: [(&str, Carrier, &str); 2] = [
        ("decline", sibling_parked_on, "question_answered"),
        (
            "failed-settlement",
            sibling_failed_halting_on,
            "attempt_finished",
        ),
    ];
    for (shape, plant, carrier) in plants {
        let tasks = three();
        let armed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut wide = Wide::started_with(
            &format!("coordinator-cancelled-halting-{shape}"),
            &tasks,
            3,
            WidePlans::default(),
            holding(&tasks, &[]),
        );
        wide.env.answers = std::sync::Arc::new(DecliningOnceArmed(std::sync::Arc::clone(&armed)));
        wide.env.halts_run = true;
        let runner = std::sync::Arc::clone(&wide.env.runner);
        let run_id = wide.run.fold().started().expect("started").run_id.clone();
        let pin = crate::engine::topology::integrate::prepared_pin_ref(&run_id, SequenceId(1));
        let manager = wide.env.fixture.manager.clone();
        let mut scheduler = cancelling(&runner, plant, move |view| {
            armed.store(true, std::sync::atomic::Ordering::SeqCst);
            released(view, |invocation| worker(invocation) == Some(TaskKey(2)))
                .or_else(|| gamma_or_the_verification(view))
        });
        let (progress, watching) = drive_watching(&mut wide, &mut scheduler);
        drop(scheduler);
        let progress =
            progress.unwrap_or_else(|error| panic!("{shape}: the halted run ends: {error}"));
        assert_eq!(outcome_of(&progress), RunOutcome::Halted, "{shape}");
        let events = wide.env.durable_events();
        let kinds = kinds_of(&events);
        let at = events
            .iter()
            .rposition(|event| event.body.kind() == carrier)
            .unwrap_or_else(|| panic!("{shape}: the carrier was appended: {kinds:?}"));
        assert_eq!(
            &kinds[at..],
            &[
                carrier,
                "attempt_charged",
                "attempt_interrupted",
                "merge_verification_interrupted",
                "run_finished"
            ],
            "{shape}: what gamma's attempt had been charged is recorded, and the closure \
             settles that attempt and then the cancelled verification, before the run's end: \
             {kinds:?}"
        );
        assert!(
            matches!(&events[at + 1].body,
                TopologyEventBody::AttemptCharged { data } if data.key == TaskKey(2)),
            "{shape}: {kinds:?}"
        );
        assert!(
            matches!(&events[at + 2].body,
                TopologyEventBody::AttemptInterrupted { data } if data.key == TaskKey(2)),
            "{shape}: {kinds:?}"
        );
        cancelled_terminal_after(&events, at, SequenceId(1), LINEAGE_CANCELLED);
        assert_eq!(
            manager
                .direct_ref_target(pin.as_str())
                .expect("the pin is readable"),
            None,
            "{shape}: the prepared pin was deleted expected-old"
        );
        let at_end = watching.intents_when("run_finished");
        assert!(
            !at_end
                .iter()
                .any(|slot| matches!(slot, crate::workspace_manager::Slot::Staging { .. }))
                && snapshot_names(at_end).is_empty(),
            "{shape}: before `run_finished` the closure had removed the staging and the \
             snapshots: {at_end:?}"
        );
        assert!(wide.run.fold().transaction().is_none(), "{shape}");
        assert!(
            wide.run.invocations_balance(),
            "{shape}: {:?}",
            wide.run.warnings()
        );
        replay_equals_live(&wide);
    }
}

pub(super) fn run_a_halting_decline_records_the_passes_its_cancelled_verification_charged_before_the_closures_terminal()
 {
    let tasks = three();
    let armed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut wide = Wide::started_with(
        "coordinator-cancelled-halting-recorded",
        &tasks,
        3,
        reviewing(3),
        holding(&tasks, &[]),
    );
    wide.env.answers = std::sync::Arc::new(DecliningOnceArmed(std::sync::Arc::clone(&armed)));
    wide.env.halts_run = true;
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let arming = std::sync::Arc::clone(&armed);
    let mut planted: Option<Vec<TopologyEventBody>> = None;
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(move |view: &Quiescent<'_>| {
            if count(view.run.events(), "task_merged") == 0 {
                return released(view, |invocation| attempt_key(invocation) == Some(0));
            }
            if let Some(events) = planted.as_mut() {
                if !events.is_empty() {
                    return Some(Release::Append(Box::new(events.remove(0))));
                }
                arming.store(true, std::sync::atomic::Ordering::SeqCst);
                return released(view, |invocation| attempt_key(invocation) == Some(2))
                    .or_else(|| released(view, sequence_invocation));
            }
            let Some(open) = view.run.fold().transaction() else {
                return released(view, |invocation| attempt_key(invocation) == Some(1));
            };
            if view
                .invoking
                .iter()
                .any(|invocation| review_pass(invocation, 2))
            {
                planted = Some(sibling_parked_on(
                    view.run,
                    TaskKey(1),
                    open.candidate.clone(),
                ));
                return Some(Release::Append(Box::new(
                    planted.as_mut().expect("planted").remove(0),
                )));
            }
            released(view, sequence_invocation)
        }),
    );
    let progress = drive(&mut wide, Some(&mut scheduler))
        .expect("the halting decline ends the run through its closure");
    drop(scheduler);
    assert_eq!(outcome_of(&progress), RunOutcome::Halted);
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    let decline = position(&kinds, "question_answered", 0);
    let (record, terminal) =
        recorded_before_its_terminal(&events, decline, SequenceId(1), LINEAGE_CANCELLED);
    let interrupted: Vec<usize> = kinds
        .iter()
        .enumerate()
        .filter(|(_, kind)| **kind == "attempt_interrupted")
        .map(|(index, _)| index)
        .collect();
    assert!(
        !interrupted.is_empty()
            && interrupted
                .iter()
                .all(|index| record < *index && *index < terminal),
        "the closure settles the attempts still in flight after the record and before the \
         cancelled verification's terminal: {kinds:?}"
    );
    assert_eq!(
        kinds.last(),
        Some(&"run_finished"),
        "the run's end follows the terminal: {kinds:?}"
    );
    records_both_passes(&wide, SequenceId(1));
    assert!(wide.run.fold().transaction().is_none());
    assert!(wide.run.invocations_balance(), "{:?}", wide.run.warnings());
    replay_equals_live(&wide);
}
