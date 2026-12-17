#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

fn resumed_into_the_interrupted_terminal(wide: Wide, shape: &str) {
    let tasks = three();
    let run_id = wide.run.fold().started().expect("started").run_id.clone();
    let pin = crate::engine::topology::integrate::prepared_pin_ref(&run_id, SequenceId(1));
    let before = wide.env.durable_events();
    let carried = before.len();
    assert!(
        terminals_of(&before, SequenceId(1)).is_empty(),
        "{shape}: the first process ended with no terminal for the cancelled verification: \
         {:?}",
        kinds_of(&before)
    );
    let (_, mut resumed) = wide
        .resume(
            "inc-2",
            RecordingRunner::new().answering(wide_responder(&tasks, &[])),
            crate::engine::topology::select::Ceiling::unlimited(),
        )
        .unwrap_or_else(|error| panic!("{shape}: the next process resumes: {error}"));
    let events = resumed.env.durable_events();
    let kinds = kinds_of(&events);
    let resumed_at = position(&kinds, "run_resumed", 0);
    let terminal = cancelled_terminal_after(&events, carried, SequenceId(1), RECOVERY_CANCELLED);
    assert!(
        terminal < resumed_at,
        "{shape}: recovery settles the cancelled verification before `run_resumed`: {kinds:?}"
    );
    assert_eq!(
        resumed
            .env
            .fixture
            .manager
            .direct_ref_target(pin.as_str())
            .expect("the pin is readable"),
        None,
        "{shape}: the prepared pin was deleted expected-old"
    );
    let intents = resumed
        .env
        .fixture
        .manager
        .intents()
        .expect("the intents are listable");
    assert!(
        !intents
            .iter()
            .any(|slot| matches!(slot, crate::workspace_manager::Slot::Staging { .. }))
            && !snapshot_names(&intents)
                .iter()
                .any(|name| name.starts_with("s1-")),
        "{shape}: the staging worktree and the sequence's snapshots were reclaimed: \
         {intents:?}"
    );
    let progress = drive(&mut resumed, None)
        .unwrap_or_else(|error| panic!("{shape}: the resumed run completes: {error}"));
    assert_eq!(outcome_of(&progress), RunOutcome::Complete, "{shape}");
    let events = resumed.env.durable_events();
    assert_eq!(
        terminals_of(&events, SequenceId(1)),
        vec!["merge_verification_interrupted"],
        "{shape}: one terminal for sequence 1 across both processes: {:?}",
        kinds_of(&events)
    );
    assert_eq!(count(&events, "task_merged"), 2, "{shape}");
    replay_equals_live(&resumed);
}

struct ShutdownOnDecline {
    inner: crate::engine::topology::seams::HarnessTopologyHooks,
    sender: std::sync::Arc<std::sync::Mutex<Option<mpsc::UnboundedSender<ToCoordinator>>>>,
}

impl TopologyHooks for ShutdownOnDecline {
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
        if events
            .last()
            .is_some_and(|event| event.body.kind() == "question_answered")
        {
            if let Some(sender) = self
                .sender
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()
            {
                assert!(
                    sender.send(ToCoordinator::Shutdown).is_ok(),
                    "the coordinator takes the shutdown"
                );
            }
        }
    }
}

pub(super) fn run_a_shutdown_after_the_decline_leaves_the_cancelled_verification_to_the_resume() {
    for shape in ["pipeline-running", "pipeline-stopped"] {
        let tasks = three();
        let mut wide = Wide::durable(
            &format!("coordinator-cancelled-shutdown-{shape}"),
            &tasks,
            3,
            WidePlans::default(),
            holding(&tasks, &[]),
        );
        let runner = std::sync::Arc::clone(&wide.env.runner);
        let gate = SequenceIdentities::new(SequenceId(1)).gate(0, 0);
        let error = if shape == "pipeline-running" {
            let mut shut = false;
            let mut scheduler = cancelling(&runner, sibling_parked_and_declined_on, move |view| {
                if shut {
                    return None;
                }
                shut = true;
                assert!(
                    view.invoking.contains(&gate),
                    "the cancelled verification's gate still runs at the shutdown"
                );
                assert!(view.injector.inject(ToCoordinator::Shutdown));
                Some(Release::Injected)
            });
            let error =
                drive(&mut wide, Some(&mut scheduler)).expect_err("a shutdown ends the command");
            drop(scheduler);
            error
        } else {
            let armed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            wide.env.answers =
                std::sync::Arc::new(DecliningOnceArmed(std::sync::Arc::clone(&armed)));
            let sender = std::sync::Arc::new(std::sync::Mutex::new(None));
            let handed = std::sync::Arc::clone(&sender);
            let mut scheduler = cancelling(&runner, sibling_parked_on, move |view| {
                *handed
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) =
                    Some(view.injector.0.clone());
                armed.store(true, std::sync::atomic::Ordering::SeqCst);
                released(view, |invocation| attempt_key(invocation) == Some(2))
            });
            let mut hooks = ShutdownOnDecline {
                inner: wide.env.hooks(),
                sender,
            };
            let pipelines = wide.env.pipelines();
            let error = wide
                .run
                .run_concurrently(
                    &wide.env.seams(),
                    &pipelines,
                    &mut hooks,
                    Some(&mut scheduler),
                )
                .expect_err("a shutdown ends the command");
            drop(scheduler);
            assert!(
                wide.run.warnings().iter().any(|warning| {
                    warning.contains("which the fold no longer holds open; it was cancelled")
                }),
                "{shape}: the coordinator had stopped the cancelled verification's pipeline \
                 before the shutdown: {:?}",
                wide.run.warnings()
            );
            error
        };
        assert!(error.to_string().contains("shut down"), "{shape}: {error}");
        let kinds = kinds_of_log(&wide);
        assert!(
            kinds.contains(&"question_answered"),
            "{shape}: the decline is durable: {kinds:?}"
        );
        resumed_into_the_interrupted_terminal(wide, shape);
    }
}

pub(super) fn run_a_synced_append_error_on_the_decline_leaves_the_cancelled_verification_to_the_resume()
 {
    let tasks = three();
    let armed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut wide = Wide::durable(
        "coordinator-cancelled-decline-append-error",
        &tasks,
        3,
        WidePlans::default(),
        holding(&tasks, &[]),
    );
    wide.env.answers = std::sync::Arc::new(DecliningOnceArmed(std::sync::Arc::clone(&armed)));
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let harness = std::sync::Arc::clone(&wide.env.harness);
    let mut scheduler = cancelling(&runner, sibling_parked_on, move |view| {
        if !armed.swap(true, std::sync::atomic::Ordering::SeqCst) {
            harness
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .arm(
                    crate::topology::effects::EffectSiteId::Event(
                        crate::topology::effects::EventSite::Append,
                    ),
                    crate::topology::effects::SubEffectPoint::Synced,
                    crate::topology::effects::InjectionMode::ErrorReturn,
                )
                .expect("the Event append supports an error return after its sync");
        }
        released(view, |invocation| attempt_key(invocation) == Some(2))
    });
    let error =
        drive(&mut wide, Some(&mut scheduler)).expect_err("the append error ends the command");
    drop(scheduler);
    let text = error.to_string();
    assert!(
        text.contains("question_answered") && text.contains("was entered and returned"),
        "the protocol's report names the decline: {text}"
    );
    assert!(
        text.contains("the proven prefix contains the line"),
        "the decline's line survives: {text}"
    );
    assert!(wide.run.fold().is_poisoned());
    assert_eq!(
        kinds_of_log(&wide).last(),
        Some(&"question_answered"),
        "nothing was appended after the error"
    );
    resumed_into_the_interrupted_terminal(wide, "synced-append-error");
}

pub(super) fn run_an_unresolved_end_in_a_cancelled_verification_ends_the_command_and_the_resume_settles_it()
 {
    use crate::engine::topology::scaffold::Ending;
    let tasks = three();
    let armed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut wide = Wide::durable(
        "coordinator-cancelled-unresolved",
        &tasks,
        3,
        WidePlans::default(),
        holding(&tasks, &[]),
    );
    wide.env.answers = std::sync::Arc::new(DecliningOnceArmed(std::sync::Arc::clone(&armed)));
    let gate = SequenceIdentities::new(SequenceId(1)).gate(0, 0);
    wide.env.runner.unresolved_when_cancelled(gate.clone());
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut scheduler = cancelling(&runner, sibling_parked_on, move |view| {
        armed.store(true, std::sync::atomic::Ordering::SeqCst);
        released(view, |invocation| attempt_key(invocation) == Some(2))
    });
    let error = drive(&mut wide, Some(&mut scheduler))
        .expect_err("nothing is appended over a process that may still run");
    drop(scheduler);
    let message = error.to_string();
    assert!(
        message.contains(&gate.render()) && message.contains("unresolved"),
        "the command ends naming the cancelled gate: {message}"
    );
    assert!(
        wide.env
            .runner
            .endings()
            .contains(&(gate, Ending::CancelledUnresolved)),
        "{:?}",
        wide.env.runner.endings()
    );
    let kinds = kinds_of_log(&wide);
    assert!(
        kinds.contains(&"question_answered"),
        "the decline is durable: {kinds:?}"
    );
    resumed_into_the_interrupted_terminal(wide, "unresolved-end");
}

pub(super) fn run_a_registry_stop_after_a_lineage_failure_records_the_cancelled_verifications_passes_and_leaves_its_terminal_to_the_resume()
 {
    let tasks = three();
    let mut wide = Wide::durable(
        "coordinator-cancelled-registry-stop",
        &tasks,
        3,
        reviewing(3),
        holding(&tasks, &[]),
    );
    let mut planted: Option<Vec<TopologyEventBody>> = None;
    let (error, at_shutdown) = stopped_inside_a_retrys_wait(
        &mut wide,
        TearAt::Fold(candidate_created_of_gamma),
        Box::new(move |view: &Quiescent<'_>| {
            if count(view.run.events(), "task_merged") == 0 {
                return released(view, |invocation| attempt_key(invocation) == Some(0));
            }
            if let Some(events) = planted.as_mut() {
                if !events.is_empty() {
                    return Some(Release::Append(Box::new(events.remove(0))));
                }
                return released(view, |invocation| attempt_key(invocation) == Some(2));
            }
            let Some(open) = view.run.fold().transaction() else {
                return released(view, |invocation| attempt_key(invocation) == Some(1));
            };
            let gamma_reviewing = view.invoking.iter().any(|invocation| {
                attempt_key(invocation) == Some(2)
                    && matches!(role_of(invocation), Some(AttemptRole::ReviewPass(_)))
            });
            if gamma_reviewing
                && view
                    .invoking
                    .iter()
                    .any(|invocation| review_pass(invocation, 2))
            {
                planted = Some(sibling_failed_on(
                    view.run,
                    TaskKey(1),
                    open.candidate.clone(),
                ));
                return Some(Release::Append(Box::new(
                    planted.as_mut().expect("planted").remove(0),
                )));
            }
            released(view, |invocation| {
                attempt_key(invocation) == Some(2)
                    && !matches!(role_of(invocation), Some(AttemptRole::ReviewPass(_)))
            })
            .or_else(|| {
                released(view, |invocation| {
                    sequence_invocation(invocation) && !review_pass(invocation, 2)
                })
            })
        }),
    );
    let sequence = SequenceId(1);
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
    let record = position(&kinds, "merge_verification_charged", 0);
    assert!(
        carrier < record,
        "the lineage failure precedes the record: {kinds:?}"
    );
    let message = error.to_string();
    assert!(
        message.contains("shut down")
            && message.contains(
                "nothing was appended but the record of the review passes a verification \
                 had charged"
            ),
        "the command ends on the shutdown, which says what it appended: {message}"
    );
    let warnings = wide.run.warnings().join("\n");
    assert!(
        warnings.contains("a registry access's wait inside a transition met a shutdown"),
        "gamma's settlement's wait answered the shutdown and stopped the run: {warnings}"
    );
    assert_eq!(
        kinds_of(wide.run.events()).get(at_shutdown..),
        Some(&["merge_verification_charged"][..]),
        "nothing but the record, made past the stop by `finish`, was appended after the \
         wait answered the shutdown"
    );
    records_both_passes(&wide, sequence);
    assert!(
        terminals_of(&events, sequence).is_empty(),
        "no terminal is appended for the cancelled verification in this process: {kinds:?}"
    );
    assert!(
        verifying(wide.run.fold(), sequence),
        "the fold still holds the cancelled verification open: {:?}",
        wide.run.fold().transaction()
    );
    assert_eq!(
        wide.run.fold().task_state(TaskKey(1)),
        Some(crate::topology::fold::TaskState::Failed)
    );
    replay_equals_live(&wide);
    published_as_the_log_authorizes(&wide);
    assert!(wide.run.invocations_balance(), "{warnings}");
    assert!(
        wide.run.stopped().is_none(),
        "the run reopens when its coordinator is gone"
    );
    resumed_into_the_interrupted_terminal(wide, "registry-stop");
}
