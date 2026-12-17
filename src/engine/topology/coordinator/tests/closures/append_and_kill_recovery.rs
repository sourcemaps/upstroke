#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_append_error_under_concurrency_cancels_pipelines_and_folds_nothing_from_memory() {
    use crate::topology::effects::SubEffectPoint;
    let tasks = three();
    for (shape, point, present) in [
        ("partial-write", SubEffectPoint::Written, false),
        ("flush-after-full-line", SubEffectPoint::WrittenFull, true),
        ("sync", SubEffectPoint::Synced, true),
    ] {
        let mut wide = Wide::durable(
            &format!("coordinator-append-error-{shape}"),
            &tasks,
            3,
            WidePlans::default(),
            holding(&tasks, &[]),
        );
        let runner = std::sync::Arc::clone(&wide.env.runner);
        let harness = std::sync::Arc::clone(&wide.env.harness);
        let mut scheduler = arming_on(&runner, harness, point);
        let error =
            drive(&mut wide, Some(&mut scheduler)).expect_err("the append error ends the command");
        drop(scheduler);
        let text = error.to_string();
        assert!(
            text.contains("candidate_prepared") && text.contains("was entered and returned"),
            "{shape}: the protocol's report names the event kind: {text}"
        );
        assert!(
            text.contains(if present {
                "the proven prefix contains the line"
            } else {
                "the proven prefix does not contain the line"
            }),
            "{shape}: the report says what the reopened prefix holds: {text}"
        );
        assert!(
            wide.run.fold().is_poisoned(),
            "{shape}: the fold is poisoned"
        );
        assert!(
            matches!(
                wide.run
                    .fold()
                    .task(TaskKey(0))
                    .and_then(|task| task.generations.first())
                    .map(|generation| &generation.class),
                Some(crate::topology::fold::GenerationClass::InFlight { .. })
            ),
            "{shape}: nothing was folded from memory: alpha is still in flight in this \
             process's fold"
        );
        assert!(
            !wide
                .run
                .events()
                .iter()
                .any(|event| event.body.kind() == "candidate_prepared"),
            "{shape}: the entered append is not in this process's events"
        );
        let durable = kinds_of_log(&wide);
        assert_eq!(
            durable.last(),
            Some(if present {
                &"candidate_prepared"
            } else {
                &"attempt_started"
            }),
            "{shape}: nothing was appended after the error, and the surviving prefix is the \
             one the report names: {durable:?}"
        );
        let cancelled: Vec<u32> = wide
            .env
            .runner
            .endings()
            .into_iter()
            .filter(|(_, ending)| *ending == crate::engine::topology::scaffold::Ending::Cancelled)
            .filter_map(|(invocation, _)| attempt_key(&invocation))
            .collect();
        let mut cancelled = cancelled;
        cancelled.sort_unstable();
        assert_eq!(
            cancelled,
            vec![1, 2],
            "{shape}: the in-flight pipelines were cancelled through the Runner"
        );
        assert_eq!(
            wide.run.discarded(),
            2,
            "{shape}: their completions were discarded, none applied to the poisoned fold"
        );
        let ledger = wide.run.broker_mut().invocations();
        assert!(ledger.balances(), "{shape}");
        assert_eq!(
            ledger.duplicates(),
            0,
            "{shape}: the protocol withdrew only what was waiting, and each running \
             registration was settled once, by its own pipeline's end report after its process \
             terminated (R-AI, as corrected in round R5)"
        );
        assert!(
            !wide.env.paths.public.join("report.json").exists(),
            "{shape}: no report from the poisoned fold"
        );
        assert!(
            wide.env.fixture.manager.execution_root().exists(),
            "{shape}: and no cleanup"
        );

        let (recovered, mut resumed) = wide
            .resume(
                "inc-2",
                holding(&tasks, &[]),
                crate::engine::topology::select::Ceiling::unlimited(),
            )
            .unwrap_or_else(|error| panic!("{shape}: the next process resumes: {error}"));
        assert_eq!(
            (recovered.interrupted, recovered.finished.clone()),
            if present {
                (2, vec![TaskKey(0)])
            } else {
                (3, Vec::new())
            },
            "{shape}: the resume follows the surviving prefix: a present line is a promotion \
             it completes, an absent one leaves alpha in flight to settle interrupted"
        );
        let runner = std::sync::Arc::clone(&resumed.env.runner);
        let mut scheduler = Scheduler::first(&runner);
        let progress = drive(&mut resumed, Some(&mut scheduler))
            .unwrap_or_else(|error| panic!("{shape}: the resumed run completes: {error}"));
        drop(scheduler);
        assert_eq!(outcome_of(&progress), RunOutcome::Complete, "{shape}");
        assert_eq!(
            count(&resumed.env.durable_events(), "task_merged"),
            3,
            "{shape}"
        );
        replay_equals_live(&resumed);
    }
}

pub(super) fn run_an_append_error_releases_a_running_invocation_only_when_its_end_establishes_its_process_gone()
 {
    use crate::engine::topology::scaffold::Ending;
    let tasks = three();
    let mut wide = Wide::durable(
        "coordinator-append-error-unresolved",
        &tasks,
        3,
        WidePlans::default(),
        holding(&tasks, &[]),
    );
    let beta = AttemptIdentities::new(TaskKey(1), GenerationId(0), AttemptNumber(1)).worker();
    let gamma = AttemptIdentities::new(TaskKey(2), GenerationId(0), AttemptNumber(1)).worker();
    wide.env.runner.unresolved_when_cancelled(beta.clone());
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let harness = std::sync::Arc::clone(&wide.env.harness);
    let mut scheduler = arming_on(
        &runner,
        harness,
        crate::topology::effects::SubEffectPoint::WrittenFull,
    );
    let error =
        drive(&mut wide, Some(&mut scheduler)).expect_err("the append error ends the command");
    drop(scheduler);
    assert!(wide.run.fold().is_poisoned(), "{error}");
    let endings = wide.env.runner.endings();
    assert!(
        endings.contains(&(beta.clone(), Ending::CancelledUnresolved))
            && endings.contains(&(gamma.clone(), Ending::Cancelled)),
        "the Runner did not establish that beta's process ended, and did establish gamma's: \
         {endings:?}"
    );
    let named = beta.render();
    assert!(
        wide.run
            .warnings()
            .iter()
            .any(|warning| warning.contains(&named) && warning.contains("did not establish")),
        "the command's end names the invocation it still holds: {:?}",
        wide.run.warnings()
    );
    let ledger = wide.run.broker_mut().invocations();
    let holders: Vec<String> = ledger
        .slots()
        .holders()
        .iter()
        .map(|holder| holder.render())
        .collect();
    assert_eq!(
        (
            ledger.running(),
            holders,
            ledger.balances(),
            ledger.settled(&gamma),
            ledger.duplicates()
        ),
        (vec![named.as_str()], vec![named.clone()], false, true, 0),
        "beta's end did not establish that its process is gone, so beta keeps its registration \
         and its pair, and the ledger does not balance; gamma's end did, and released it once. \
         Neither was settled by the append-error protocol before its pipeline reported its end: \
         (running, pair holders, balances, gamma settled, duplicate settlements)"
    );
}

pub(super) fn run_append_error_inside_closure_ends_command_and_resume_completes_closure_at_width_three()
 {
    use crate::topology::effects::{InjectionMode, SubEffectPoint};
    for (shape, point, survived) in [
        ("partial-write", SubEffectPoint::Written, 0_usize),
        ("sync", SubEffectPoint::Synced, 1),
    ] {
        let mut wide = durable_halting_on_gamma(&format!("coordinator-closure-error-{shape}"));
        let runner = std::sync::Arc::clone(&wide.env.runner);
        let mut scheduler = gamma_first(&runner);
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
            .expect_err("the closure's append error ends the command");
        drop(scheduler);
        assert!(
            error.to_string().contains("attempt_interrupted"),
            "{shape}: the protocol names the closure's first append: {error}"
        );
        assert!(wide.run.fold().is_poisoned(), "{shape}");
        let kinds = kinds_of_log(&wide);
        assert_eq!(
            kinds
                .iter()
                .filter(|kind| **kind == "attempt_interrupted")
                .count(),
            survived,
            "{shape}: the surviving prefix is the one the report names: {kinds:?}"
        );
        assert!(
            !kinds.contains(&"run_finished"),
            "{shape}: nothing after the error"
        );
        assert!(
            !wide.env.paths.public.join("report.json").exists(),
            "{shape}: no report from the poisoned fold"
        );
        let (recovered, resumed) = finish_resumed_halted(wide, shape);
        assert_eq!(
            recovered.interrupted,
            2 - survived,
            "{shape}: recovery settles what the surviving prefix leaves in flight"
        );
        ends_once_halted(&resumed, shape);
    }
}

pub(super) fn run_kill_inside_closure_recovers_at_width_three() {
    for (shape, survived) in [("torn", 0_usize), ("complete", 1)] {
        let handoff = crate::engine::topology::scaffold::kill_dir(&format!(
            "coordinator-closure-kill-{shape}"
        ));
        let temporary = crate::engine::topology::scaffold::kill_dir("tmp");
        let mut environment = vec![
            ("UPSTROKE_TEST_KILL_DIR", handoff.path().as_os_str()),
            ("UPSTROKE_TEST_KILL_SHAPE", std::ffi::OsStr::new(shape)),
        ];
        environment.extend(crate::engine::topology::scaffold::child_temporary_of(
            temporary.path(),
        ));
        let status = crate::workspace_manager::fixture::run_kill_child_within(
            "engine::topology::coordinator::tests::closure_kill_child_at_width_three",
            &environment,
            crate::engine::topology::scaffold::KILL_CHILD_BOUND,
        )
        .unwrap_or_else(|| panic!("{shape}: the kill child did not end in time"));
        assert!(
            crate::workspace_manager::fixture::died_by_abort(&status),
            "{shape}: the child died inside the closure: {status:?}"
        );
        let root = std::fs::read_to_string(handoff.path().join(KILL_HANDOFF))
            .unwrap_or_else(|error| panic!("{shape}: the child left no handoff: {error}"));
        let mut env = crate::engine::topology::scaffold::WideEnv::adopted(
            std::path::PathBuf::from(root),
            &three(),
            3,
            WidePlans::default(),
        );
        halting(&mut env);
        let kinds: Vec<&str> = kinds_of(&env.durable_events());
        assert!(
            kinds.contains(&"question_answered") && !kinds.contains(&"run_finished"),
            "{shape}: the child halted and died before the end: {kinds:?}"
        );
        assert_eq!(
            kinds
                .iter()
                .filter(|kind| **kind == "attempt_interrupted")
                .count(),
            survived,
            "{shape}: {kinds:?}"
        );
        let tasks = three();
        let (recovered, resumed) = env
            .resume(
                "inc-2",
                RecordingRunner::new().answering(wide_responder(&tasks, &[])),
                crate::engine::topology::select::Ceiling::unlimited(),
            )
            .unwrap_or_else(|error| panic!("{shape}: the next process resumes: {error}"));
        assert_eq!(recovered.interrupted, 2 - survived, "{shape}");
        let mut resumed = resumed;
        let progress = drive(&mut resumed, None).unwrap_or_else(|error| panic!("{shape}: {error}"));
        assert_eq!(outcome_of(&progress), RunOutcome::Halted, "{shape}");
        ends_once_halted(&resumed, shape);
    }
}
