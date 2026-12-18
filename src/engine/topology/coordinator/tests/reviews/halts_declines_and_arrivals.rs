#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

fn toward_arrival(view: &Quiescent<'_>) -> Option<Option<Release>> {
    if count(view.run.events(), "task_merged") == 0 {
        return Some(released(view, |invocation| {
            attempt_key(invocation) == Some(0)
        }));
    }
    if view.run.fold().transaction().is_none() {
        return Some(released(view, |invocation| {
            attempt_key(invocation) == Some(1)
        }));
    }
    if verification_live(view) {
        return Some(
            released(view, |invocation| worker(invocation) == Some(TaskKey(2)))
                .or_else(|| released(view, sequence_invocation)),
        );
    }
    None
}

fn gamma_gate(view: &Quiescent<'_>) -> Option<InvocationId> {
    view.invoking
        .iter()
        .find(|invocation| {
            attempt_key(invocation) == Some(2)
                && matches!(role_of(invocation), Some(AttemptRole::Gate(_)))
        })
        .cloned()
}

fn halting_on_gamma_reviewing(tag: &str, verify_reviewers: usize, durable: bool) -> Wide {
    let tasks = three();
    let runner = RecordingRunner::new().answering(
        crate::engine::topology::scaffold::wide_responder_asking(&tasks, &[], &[2]),
    );
    runner.hold();
    let mut wide = if durable {
        Wide::durable(tag, &tasks, 3, reviewing(verify_reviewers), runner)
    } else {
        Wide::started_with(tag, &tasks, 3, reviewing(verify_reviewers), runner)
    };
    halting(&mut wide.env);
    wide
}

fn halting_at_the_third_pass(runner: &RecordingRunner) -> Scheduler<'_> {
    Scheduler::scripted(
        runner,
        Box::new(|view: &Quiescent<'_>| {
            if count(view.run.events(), "task_merged") == 0 {
                return released(view, |invocation| attempt_key(invocation) == Some(0));
            }
            if view.run.fold().transaction().is_none() {
                return released(view, |invocation| attempt_key(invocation) == Some(1));
            }
            if view
                .invoking
                .iter()
                .any(|invocation| review_pass(invocation, 2))
            {
                return released(view, |invocation| attempt_key(invocation) == Some(2));
            }
            released(view, sequence_invocation)
        }),
    )
}

fn ledger_row(
    wide: &Wide,
    sequence: SequenceId,
) -> (crate::engine::topology::report::LedgerRow, String) {
    let run_id = wide.run.fold().started().expect("started").run_id.clone();
    let report = crate::engine::topology::report::TopologyReport::derive(
        &run_id,
        wide.run.fold(),
        &wide.env.durable_events(),
    )
    .expect("the report derives");
    let row = report
        .integration_ledger
        .iter()
        .find(|row| row.sequence == sequence.0)
        .cloned()
        .expect("the sequence has a ledger row");
    (row, report.render())
}

pub(super) fn a_halt_after_the_verifications_two_pass_result_arrived_records_both_before_the_interrupted_terminal()
 {
    let mut wide = halting_on_gamma_reviewing("coordinator-o14-r5", 2, false);
    let polls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    wide.env.answers = std::sync::Arc::new(DecliningAtPoll(std::sync::Arc::clone(&polls)));
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(|view: &Quiescent<'_>| {
            if !view.run.fold().questions_open() {
                return released(view, |invocation| attempt_key(invocation) == Some(2));
            }
            if count(view.run.events(), "task_merged") == 0 {
                return released(view, |invocation| attempt_key(invocation) == Some(0));
            }
            if view.run.fold().transaction().is_none() {
                return released(view, |invocation| attempt_key(invocation) == Some(1));
            }
            let last = released(view, |invocation| review_pass(invocation, 1));
            if last.is_some() {
                polls.store(2, std::sync::atomic::Ordering::SeqCst);
                return last;
            }
            released(view, sequence_invocation)
        }),
    );
    let progress = drive(&mut wide, Some(&mut scheduler)).expect("the halted run ends");
    drop(scheduler);
    assert_eq!(outcome_of(&progress), RunOutcome::Halted);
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
        "{kinds:?}"
    );
    assert_eq!(
        wide.run.discarded(),
        0,
        "the result was accepted before the halt: {:?}",
        wide.run.warnings()
    );
    let sequence = SequenceId(1);
    records_both_passes(&wide, sequence);
    let (row, rendered) = ledger_row(&wide, sequence);
    assert_eq!(
        (
            row.reviews,
            row.terminal.as_str(),
            row.review_cost_incomplete
        ),
        (2, "merge_verification_interrupted", true),
        "{row:?}"
    );
    assert!(
        rendered.contains("(2 review(s), cost at least $0.5000 (?))"),
        "the report reads the record as a lower bound: {rendered}"
    );
    replay_equals_live(&wide);
}

pub(super) fn a_shutdown_after_the_verifications_two_pass_result_arrived_records_both() {
    let tasks = three();
    let mut wide = Wide::started_with(
        "coordinator-o14-r6",
        &tasks,
        3,
        reviewing(2),
        holding(&tasks, &[]),
    );
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut shut = false;
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(move |view: &Quiescent<'_>| {
            if shut {
                return None;
            }
            if let Some(release) = toward_arrival(view) {
                return release;
            }
            assert!(
                gamma_gate(view).is_some(),
                "gamma's gate holds its snapshot"
            );
            shut = true;
            assert!(view.injector.inject(ToCoordinator::Shutdown));
            Some(Release::Injected)
        }),
    );
    let error = drive(&mut wide, Some(&mut scheduler)).expect_err("the shutdown ends the command");
    drop(scheduler);
    let message = error.to_string();
    assert!(
        message.contains("shut down")
            && message.contains(
                "nothing was appended but the record of the review passes a verification \
                 had charged"
            ),
        "the shutdown's error says what it appended: {message}"
    );
    let sequence = SequenceId(1);
    records_both_passes(&wide, sequence);
    let events = wide.env.durable_events();
    assert!(
        terminals_of(&events, sequence).is_empty(),
        "{:?}",
        kinds_of(&events)
    );
    replay_equals_live(&wide);
}

pub(super) fn another_pipelines_error_after_the_verifications_two_pass_result_arrived_records_both()
{
    let tasks = three();
    let mut wide = Wide::started_with(
        "coordinator-o14-r7",
        &tasks,
        3,
        reviewing(2),
        holding(&tasks, &[]),
    );
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let panicking = std::sync::Arc::clone(&runner);
    let mut acted = false;
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(move |view: &Quiescent<'_>| {
            if acted {
                return None;
            }
            if let Some(release) = toward_arrival(view) {
                return release;
            }
            let gate = gamma_gate(view).expect("gamma's gate holds its snapshot");
            acted = true;
            panicking.panic_when_released(gate.clone());
            Some(Release::Invocation(gate))
        }),
    );
    let error = drive(&mut wide, Some(&mut scheduler)).expect_err("gamma's panic ends the command");
    drop(scheduler);
    assert!(
        error.to_string().contains("a pipeline panicked"),
        "the other pipeline's error ends the command: {error}"
    );
    let sequence = SequenceId(1);
    records_both_passes(&wide, sequence);
    let events = wide.env.durable_events();
    assert!(
        terminals_of(&events, sequence).is_empty(),
        "{:?}",
        kinds_of(&events)
    );
    replay_equals_live(&wide);
}

pub(super) fn a_halt_while_a_paid_verification_runs_records_the_two_passes_its_cancelled_pipeline_reports()
 {
    let mut wide = halting_on_gamma_reviewing("coordinator-o14-r9", 3, false);
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut scheduler = halting_at_the_third_pass(&runner);
    let progress = drive(&mut wide, Some(&mut scheduler)).expect("the halted run ends");
    drop(scheduler);
    assert_eq!(outcome_of(&progress), RunOutcome::Halted);
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    let halted = position(&kinds, "question_answered", 0);
    let record = position(&kinds, "merge_verification_charged", 0);
    let interrupted = position(&kinds, "merge_verification_interrupted", 0);
    let end = position(&kinds, "run_finished", 0);
    assert!(
        halted < record && record < interrupted && interrupted < end,
        "the record, then the closure's interrupted terminal, then the end: {kinds:?}"
    );
    let third = SequenceIdentities::new(SequenceId(1)).review_pass(2, 0);
    assert!(
        wide.env
            .runner
            .endings()
            .contains(&(third, crate::engine::topology::scaffold::Ending::Cancelled)),
        "the third pass, held when the halt came, was cancelled: {:?}",
        wide.env.runner.endings()
    );
    records_both_passes(&wide, SequenceId(1));
    replay_equals_live(&wide);
}

pub(super) fn a_decline_while_a_paid_verification_runs_records_its_two_passes_against_the_released_sequence()
 {
    let tasks = three();
    let armed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut wide = Wide::started_with(
        "coordinator-o14-r10",
        &tasks,
        3,
        reviewing(3),
        holding(&tasks, &[]),
    );
    wide.env.answers = std::sync::Arc::new(DecliningOnceArmed(std::sync::Arc::clone(&armed)));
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
        .expect("the decline fails beta's lineage and the run goes on to its end");
    drop(scheduler);
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    let decline = position(&kinds, "question_answered", 0);
    let record = position(&kinds, "merge_verification_charged", 0);
    assert!(
        decline < record,
        "the record follows the decline that released the verification: {kinds:?}"
    );
    recorded_before_its_terminal(&events, decline, SequenceId(1), LINEAGE_CANCELLED);
    records_both_passes(&wide, SequenceId(1));
    replay_equals_live(&wide);
}

pub(super) fn a_decline_after_the_verifications_two_pass_result_arrived_records_both_against_the_released_sequence()
 {
    let tasks = three();
    let armed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut wide = Wide::started_with(
        "coordinator-o14-r11",
        &tasks,
        3,
        reviewing(2),
        holding(&tasks, &[]),
    );
    wide.env.answers = std::sync::Arc::new(DecliningOnceArmed(std::sync::Arc::clone(&armed)));
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let arming = std::sync::Arc::clone(&armed);
    let mut planted: Option<Vec<TopologyEventBody>> = None;
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(move |view: &Quiescent<'_>| {
            if let Some(events) = planted.as_mut() {
                if !events.is_empty() {
                    return Some(Release::Append(Box::new(events.remove(0))));
                }
                if !arming.swap(true, std::sync::atomic::Ordering::SeqCst) {
                    return gamma_gate(view).map(Release::Invocation);
                }
                return None;
            }
            if let Some(release) = toward_arrival(view) {
                return release;
            }
            assert!(
                gamma_gate(view).is_some(),
                "gamma's gate holds its snapshot"
            );
            let open = view
                .run
                .fold()
                .transaction()
                .expect("beta's verification is open")
                .candidate
                .clone();
            planted = Some(sibling_parked_on(view.run, TaskKey(1), open));
            Some(Release::Append(Box::new(
                planted.as_mut().expect("planted").remove(0),
            )))
        }),
    );
    let progress = drive(&mut wide, Some(&mut scheduler))
        .expect("the decline fails beta's lineage and the run goes on to its end");
    drop(scheduler);
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    let decline = position(&kinds, "question_answered", 0);
    let record = position(&kinds, "merge_verification_charged", 0);
    assert!(decline < record, "{kinds:?}");
    assert_eq!(
        wide.run.discarded(),
        0,
        "the result was accepted before the decline: {:?}",
        wide.run.warnings()
    );
    recorded_before_its_terminal(&events, decline, SequenceId(1), LINEAGE_CANCELLED);
    records_both_passes(&wide, SequenceId(1));
    replay_equals_live(&wide);
}

pub(super) fn the_charged_records_append_error_in_finish_replaces_the_halt_and_runs_no_closure() {
    use crate::topology::effects::{InjectionMode, SubEffectPoint};
    for (shape, point, present) in [
        ("partial-write", SubEffectPoint::Written, false),
        ("sync", SubEffectPoint::Synced, true),
    ] {
        let mut wide = halting_on_gamma_reviewing(&format!("coordinator-o14-r21-{shape}"), 3, true);
        let runner = std::sync::Arc::clone(&wide.env.runner);
        let mut scheduler = halting_at_the_third_pass(&runner);
        let mut hooks = HaltArming::over(&wide, point, InjectionMode::ErrorReturn);
        let pipelines = wide.env.pipelines();
        let error = wide
            .run
            .run_concurrently(
                &wide.env.seams(),
                &pipelines,
                &mut hooks,
                Some(&mut scheduler),
            )
            .expect_err("the record's own append fails");
        drop(scheduler);
        let message = error.to_string();
        assert!(
            message.contains("merge_verification_charged")
                && message.contains("was entered and returned"),
            "{shape}: the command's error is the record's append error, not the halt: \
             {message}"
        );
        assert!(
            wide.run.warnings().iter().any(|warning| warning
                .contains("ends the command in place of what had ended the verification")
                && warning.contains("a halting settlement")),
            "{shape}: a warning names the halting settlement: {:?}",
            wide.run.warnings()
        );
        let durable = kinds_of_log(&wide);
        let halted = position(&durable, "question_answered", 0);
        assert!(
            !durable[halted..].contains(&"merge_verification_interrupted")
                && !durable.contains(&"run_finished"),
            "{shape}: no closure ran: {durable:?}"
        );
        assert_eq!(
            durable.last(),
            Some(if present {
                &"merge_verification_charged"
            } else {
                &"question_answered"
            }),
            "{shape}: {durable:?}"
        );
        assert!(
            wide.run.fold().halted_at().is_some(),
            "{shape}: the halt is recorded in the fold"
        );
        let (_, resumed) = finish_resumed_halted(wide, shape);
        if present {
            records_both_passes(&resumed, SequenceId(1));
        } else {
            assert!(charged_records(&resumed.env.durable_events()).is_empty());
        }
    }
}
