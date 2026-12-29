#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;

pub(super) fn run_a_retried_worker_is_told_what_the_last_attempt_failed_on() {
    use crate::engine::topology::run::{RunSeams, TopologyRun};
    use crate::engine::topology::select::Ceiling;

    let fixture = Fixture::build(
        "driver-brief",
        Damage {
            two_tier: true,
            ..Damage::default()
        },
    );

    let harness = harness();
    let (_recovered, handle) =
        resume_with_real_refs(&fixture, &harness).expect("the healthy resume completes");

    let mut run = TopologyRun::resumed(handle, fixture.inputs(), Ceiling::unlimited());
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&harness));
    let sleeper = RecordingSleeper::default();
    let manager = fixture.manager();
    let runner = RecordingRunner::editing();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::erroring();
    let paths = crate::rundir::RunPaths::with_private_root(
        &fixture.repo_root,
        &fixture.started.run_id,
        &fixture.private_root,
    );
    paths.create().expect("the run directories are creatable");
    let plans = crate::engine::assembly::FrozenPlans {
        adapters: &adapters,
        paths: &paths,
        gates: &[],
        pools: &[],
        caps: &[],
        worker_timeout: std::time::Duration::from_secs(300),
        decisions: &[],
    };
    let seams = RunSeams {
        manager: &manager,
        clock: &Frozen,
        sleeper: &sleeper,
        runner: &runner,
        adapters: &adapters,
        paths: &paths,
        plans: &plans,
        reviews: &crate::engine::attempt::LegacyReviewPasses,
        input_policy: &crate::engine::attempt::LegacyReviewInputPolicy,
        answers: &crate::interaction::UnattendedAnswers,
        ids: &FixedIds,
        halts_run: false,
    };

    run.step(&seams, &mut hooks)
        .expect("the first attempt settles");
    run.step(&seams, &mut hooks)
        .expect("the second attempt settles");

    let prompts: Vec<String> = runner
        .requests()
        .into_iter()
        .filter(|request| request.role == crate::runner::ExecutionRole::Implement)
        .map(|request| String::from_utf8_lossy(&request.command.stdin).into_owned())
        .collect();
    assert!(
        prompts.len() >= 2,
        "the fixture ran {} implementer(s); this test needs a second attempt to \
         have a prompt at all",
        prompts.len()
    );
    assert!(
        prompts[1].len() > prompts[0].len(),
        "the second worker's prompt is no longer than the first's, so nothing \
         was carried forward:\n--- first ---\n{}\n--- second ---\n{}",
        prompts[0],
        prompts[1]
    );

    let settled: Vec<serde_json::Value> = TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the log parses")
        .into_iter()
        .filter_map(|event| match event.body {
            TopologyEventBody::AttemptFinished { data } => {
                serde_json::to_value(data.record.failure.as_ref()?).ok()
            }
            _ => None,
        })
        .collect();
    assert!(
        !settled.is_empty(),
        "no failed settlement in the log, so the assertion below is vacuous"
    );
    assert!(
        settled
            .iter()
            .any(|failure| failure["detail"].as_str().is_some_and(|d| !d.is_empty())),
        "every failed attempt this run settled carries `detail: null`, so the \
         schema-4 driver is asking for the legacy carrier and §11.4's feedback \
         is durable nowhere: {settled:?}"
    );
}

pub(in super::super) fn run_the_retaining_incarnation_retries_in_place() {
    use crate::engine::topology::run::{Progress, RunSeams, TopologyRun};
    use crate::engine::topology::select::Ceiling;

    const RETRY_POOL: &str = "the-retrying-agents-pool";

    let fixture = Fixture::healthy("driver-retries");
    let caps = vec![(
        crate::engine::topology::scaffold::AGENT.to_owned(),
        crate::agent::Caps {
            version: "1.2.3".to_owned(),
            json_output: true,
            session_resume: true,
            cost_reporting: true,
            read_only_mode: true,
            acp: false,
            model_list: false,
            models: None,
        },
    )];
    let harness = harness();
    let (_recovered, handle) =
        resume_with_real_refs(&fixture, &harness).expect("the healthy resume completes");

    let mut run = TopologyRun::resumed(handle, fixture.inputs(), Ceiling::unlimited());
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&harness));
    let sleeper = RecordingSleeper::default();
    let manager = fixture.manager();
    let runner = RecordingRunner::editing();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::erroring();
    let paths = crate::rundir::RunPaths::with_private_root(
        &fixture.repo_root,
        &fixture.started.run_id,
        &fixture.private_root,
    );
    paths.create().expect("the run directories are creatable");
    let pools = vec![crate::capacity::Pool::discovered(
        RETRY_POOL,
        crate::capacity::PoolKind::SubscriptionWindow,
        crate::engine::topology::scaffold::AGENT,
        vec![crate::capacity::Source::Signals],
    )];
    let plans = crate::engine::assembly::FrozenPlans {
        adapters: &adapters,
        paths: &paths,
        gates: &[],
        pools: &pools,
        caps: &caps,
        worker_timeout: std::time::Duration::from_secs(300),
        decisions: &[],
    };
    let seams = RunSeams {
        manager: &manager,
        clock: &Frozen,
        sleeper: &sleeper,
        runner: &runner,
        adapters: &adapters,
        paths: &paths,
        plans: &plans,
        reviews: &crate::engine::attempt::LegacyReviewPasses,
        input_policy: &crate::engine::attempt::LegacyReviewInputPolicy,
        answers: &crate::interaction::UnattendedAnswers,
        ids: &FixedIds,
        halts_run: false,
    };

    let first = run
        .step(&seams, &mut hooks)
        .expect("the first attempt settles");
    let Progress::Settled { accepted, .. } = first else {
        panic!("the first iteration did not settle: {first:?}");
    };
    assert!(!accepted, "an agent error is not an acceptable attempt");

    let retained = TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the log parses")
        .into_iter()
        .filter_map(|event| match event.body {
            TopologyEventBody::AttemptFinished { data } => Some(data.settlement),
            _ => None,
        })
        .next_back()
        .expect("the first attempt settled");
    assert!(
        matches!(retained, AttemptSettlement::Retained { .. }),
        "the generation did not retain its session: {retained:?}"
    );

    let second = run
        .step(&seams, &mut hooks)
        .expect("the retry runs in the retained generation");
    let Progress::Settled { key, .. } = second else {
        panic!("the second iteration did not run a retry: {second:?}");
    };
    assert_eq!(key, TaskKey(0));

    let starts: Vec<(u32, bool, Option<String>)> = TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the log parses")
        .into_iter()
        .filter_map(|event| match event.body {
            TopologyEventBody::AttemptStarted { data } => Some((
                data.attempt.0,
                data.resume_session.is_some(),
                data.pool.clone(),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        starts,
        vec![
            (1, false, Some(RETRY_POOL.to_owned())),
            (2, true, Some(RETRY_POOL.to_owned())),
        ],
        "the retry is not the same generation's second attempt on a resumed session, drawing on \
         the pool the assembler resolves for its agent. A `None` here is the ledger and the plan \
         disagreeing about which subscription one attempt drained"
    );
    assert_eq!(
        durable_kinds(&fixture)
            .iter()
            .filter(|kind| *kind == "task_dispatched")
            .count(),
        1,
        "the retry opened a fresh generation instead of continuing the retained one"
    );

    let briefed = runner
        .requests()
        .iter()
        .filter(|request| request.role == crate::runner::ExecutionRole::Implement)
        .filter(|request| {
            request
                .command
                .args
                .iter()
                .any(|arg| arg.contains("agent error"))
        })
        .count();
    assert_eq!(
        briefed, 1,
        "exactly one of the two worker prompts should carry the previous \
         attempt's failure, and it is the second"
    );

    assert!(
        run.invocations_balance(),
        "the invocation ledger does not balance, so some process was \
         registered and never settled"
    );

    let resumed = runner
        .requests()
        .iter()
        .filter(|request| request.role == crate::runner::ExecutionRole::Implement)
        .filter(|request| request.command.args.iter().any(|arg| arg == "--resume"))
        .count();
    assert_eq!(
        resumed, 1,
        "exactly one of the two worker invocations should carry a session to \
         resume, and it is the second"
    );
}

pub(super) fn run_the_driver_escalates_onto_the_rung_above() {
    use crate::engine::topology::run::{RunSeams, TopologyRun};
    use crate::engine::topology::select::Ceiling;

    let fixture = Fixture::build(
        "driver-escalates",
        Damage {
            two_tier: true,
            ..Damage::default()
        },
    );

    let harness = harness();
    let (_recovered, handle) =
        resume_with_real_refs(&fixture, &harness).expect("the healthy resume completes");

    let mut run = TopologyRun::resumed(handle, fixture.inputs(), Ceiling::unlimited());
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&harness));
    let sleeper = RecordingSleeper::default();
    let manager = fixture.manager();
    let runner = RecordingRunner::editing();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::erroring();
    let paths = crate::rundir::RunPaths::with_private_root(
        &fixture.repo_root,
        &fixture.started.run_id,
        &fixture.private_root,
    );
    paths.create().expect("the run directories are creatable");
    let plans = crate::engine::assembly::FrozenPlans {
        adapters: &adapters,
        paths: &paths,
        gates: &[],
        pools: &[],
        caps: &[],
        worker_timeout: std::time::Duration::from_secs(300),
        decisions: &[],
    };
    let seams = RunSeams {
        manager: &manager,
        clock: &Frozen,
        sleeper: &sleeper,
        runner: &runner,
        adapters: &adapters,
        paths: &paths,
        plans: &plans,
        reviews: &crate::engine::attempt::LegacyReviewPasses,
        input_policy: &crate::engine::attempt::LegacyReviewInputPolicy,
        answers: &crate::interaction::UnattendedAnswers,
        ids: &FixedIds,
        halts_run: false,
    };

    run.step(&seams, &mut hooks)
        .expect("the first attempt settles");

    let escalated = TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the log parses")
        .into_iter()
        .find_map(|event| match event.body {
            TopologyEventBody::AttemptFinished { data } => match data.settlement {
                AttemptSettlement::Closed {
                    transition: SettlementTransition::Escalated { rung },
                    ..
                } => Some(rung),
                _ => None,
            },
            _ => None,
        })
        .expect("the exhausted rung escalates");

    assert_eq!(
        escalated, 1,
        "the driver recorded an escalation onto rung {escalated}, the rung it is \
         leaving. The fold assigns `task.rung` from this number and resets the \
         allowance, so the task is selected again at the same tier and loops \
         forever — never reaching the tier its chain escalated it to"
    );

    run.step(&seams, &mut hooks)
        .expect("the second attempt settles");
    let ran_at = TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the log parses")
        .into_iter()
        .filter_map(|event| match event.body {
            TopologyEventBody::AttemptStarted { data } => Some(data.binding.model.clone()),
            _ => None,
        })
        .next_back()
        .expect("the driver started a second attempt");
    assert_eq!(
        ran_at, "claude-fable-5",
        "the escalated task ran at {ran_at}, which is rung 0's model"
    );

    run.step(&seams, &mut hooks)
        .expect("the exhausted chain settles");
    let parked = TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the log parses")
        .into_iter()
        .find_map(|event| match event.body {
            TopologyEventBody::AttemptFinished { data } => match data.settlement {
                AttemptSettlement::Closed {
                    transition: SettlementTransition::Parked { question },
                    ..
                } => Some(question),
                _ => None,
            },
            _ => None,
        })
        .expect("the exhausted chain parks a question");

    assert!(
        parked.context.contains("2 attempt(s) across 2 rung(s)"),
        "the human is told the wrong history of this task. Two attempts across \
         two rungs failed; the question says:\n{}",
        parked.context
    );
}

pub(super) fn run_the_driver_dispatches_at_the_rung_the_log_records() {
    use crate::engine::topology::run::{RunSeams, TopologyRun};
    use crate::engine::topology::select::Ceiling;

    let fixture = Fixture::build(
        "driver-rung",
        Damage {
            two_tier: true,
            extra: vec![
                dispatched(),
                attempt_started(1),
                attempt_finished(
                    1,
                    AttemptSettlement::Closed {
                        transition: SettlementTransition::Escalated { rung: 1 },
                        lease: LeaseDisposition::PredictedReleased,
                    },
                ),
            ],
            ..Damage::default()
        },
    );

    let harness = harness();
    let (_recovered, handle) =
        resume_with_real_refs(&fixture, &harness).expect("the healthy resume completes");

    let mut run = TopologyRun::resumed(handle, fixture.inputs(), Ceiling::unlimited());
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&harness));
    let sleeper = RecordingSleeper::default();
    let manager = fixture.manager();
    let runner = RecordingRunner::editing();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::erroring();
    let paths = crate::rundir::RunPaths::with_private_root(
        &fixture.repo_root,
        &fixture.started.run_id,
        &fixture.private_root,
    );
    paths.create().expect("the run directories are creatable");
    let plans = crate::engine::assembly::FrozenPlans {
        adapters: &adapters,
        paths: &paths,
        gates: &[],
        pools: &[],
        caps: &[],
        worker_timeout: std::time::Duration::from_secs(300),
        decisions: &[],
    };
    let seams = RunSeams {
        manager: &manager,
        clock: &Frozen,
        sleeper: &sleeper,
        runner: &runner,
        adapters: &adapters,
        paths: &paths,
        plans: &plans,
        reviews: &crate::engine::attempt::LegacyReviewPasses,
        input_policy: &crate::engine::attempt::LegacyReviewInputPolicy,
        answers: &crate::interaction::UnattendedAnswers,
        ids: &FixedIds,
        halts_run: false,
    };

    run.step(&seams, &mut hooks).expect("the attempt settles");

    let ran_at = TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the log parses")
        .into_iter()
        .filter_map(|event| match event.body {
            TopologyEventBody::AttemptStarted { data } => Some(data.binding.model.clone()),
            _ => None,
        })
        .next_back()
        .expect("the driver started an attempt");

    assert_eq!(
        ran_at, "claude-fable-5",
        "the task escalated onto rung 1 and the driver ran it at {ran_at}, which \
         is rung 0's model. An escalated task dispatched at rung 0 never reaches \
         the tier its chain escalated it to, and the only symptom is a task that \
         never gets better"
    );
}

pub(super) fn run_a_crash_does_not_erase_what_the_last_attempt_was_told_to_fix() {
    const TAIL: &str = "error[E0308]: mismatched types\n  --> src/alpha.rs:12:9\n   \
                        expected `u32`, found `&str`";

    let fixture = Fixture::build(
        "driver-brief-resume",
        Damage {
            extra: vec![
                dispatched(),
                attempt_started(1),
                attempt_finished_failing(
                    1,
                    crate::ladder::FailureKind::GateFailed,
                    "gate `cargo test` failed: 1 failed",
                    TAIL,
                    AttemptSettlement::Closed {
                        transition: SettlementTransition::Retry,
                        lease: LeaseDisposition::PredictedReleased,
                    },
                ),
            ],
            ..Damage::default()
        },
    );

    let runner = RecordingRunner::editing();
    let prompts = drive_one_attempt(&fixture, &runner);

    assert_eq!(
        prompts.len(),
        1,
        "the resumed run dispatched {} implementer(s); this test needs exactly \
         the one the log entitles it to",
        prompts.len()
    );
    assert!(
        prompts[0].contains(TAIL),
        "the retry after the crash was not told what the gate printed. §11.4 \
         sends the gate log back to the same rung, and this prompt carries none \
         of it:\n--- prompt ---\n{}",
        prompts[0]
    );
}

pub(super) fn run_an_escalation_after_a_crash_carries_the_accumulated_feedback() {
    const FIRST_SUMMARY: &str = "review failed: the parser accepts a trailing comma";
    const SECOND_SUMMARY: &str = "review failed: the empty list still panics";
    const SECOND_DETAIL: &str = "- reject a trailing comma in `parse_list`\n\
                                 - the empty list must round-trip";

    let fixture = Fixture::build(
        "driver-brief-escalate",
        Damage {
            deep_ladder: true,
            extra: vec![
                dispatched(),
                attempt_started(1),
                attempt_finished_failing(
                    1,
                    crate::ladder::FailureKind::ReviewFailed,
                    FIRST_SUMMARY,
                    "- reject a trailing comma in `parse_list`",
                    AttemptSettlement::Closed {
                        transition: SettlementTransition::Retry,
                        lease: LeaseDisposition::PredictedReleased,
                    },
                ),
                in_generation(GenerationId(1), dispatched()),
                in_generation(GenerationId(1), attempt_started(1)),
                in_generation(
                    GenerationId(1),
                    attempt_finished_failing(
                        1,
                        crate::ladder::FailureKind::ReviewFailed,
                        SECOND_SUMMARY,
                        SECOND_DETAIL,
                        AttemptSettlement::Closed {
                            transition: SettlementTransition::Escalated { rung: 1 },
                            lease: LeaseDisposition::PredictedReleased,
                        },
                    ),
                ),
            ],
            ..Damage::default()
        },
    );

    let runner = RecordingRunner::editing();
    let prompts = drive_one_attempt(&fixture, &runner);
    assert_eq!(
        prompts.len(),
        1,
        "the resumed run dispatched {} implementer(s); this test needs the \
         escalation the log entitles it to",
        prompts.len()
    );
    let prompt = &prompts[0];

    for summary in [FIRST_SUMMARY, SECOND_SUMMARY] {
        assert!(
            prompt.contains(summary),
            "the escalated worker was not told `{summary}`. §11.4 carries the \
             accumulated feedback onto the next rung, and this prompt carries \
             part of it at best:\n--- prompt ---\n{prompt}"
        );
    }
    assert!(
        prompt.contains(SECOND_DETAIL),
        "the escalated worker was not given the reviewer's required changes \
         verbatim. §11.2 is what the retry gets back, and after a crash it \
         reached this prompt as a summary or not at \
         all:\n--- prompt ---\n{prompt}"
    );
    assert!(
        prompt.contains("Earlier attempts at this task failed"),
        "the escalated worker's prompt has no accumulated section, so at most \
         one record below its rung reached it:\n--- prompt ---\n{prompt}"
    );
}

pub(super) fn run_a_log_predating_the_detail_field_folds_and_resumes() {
    let fixture = Fixture::build(
        "driver-brief-oldlog",
        Damage {
            extra: vec![
                dispatched(),
                attempt_started(1),
                attempt_finished_failing(
                    1,
                    crate::ladder::FailureKind::GateFailed,
                    "gate `cargo test` failed: 1 failed",
                    "error[E0308]: mismatched types",
                    AttemptSettlement::Closed {
                        transition: SettlementTransition::Retry,
                        lease: LeaseDisposition::PredictedReleased,
                    },
                ),
            ],
            ..Damage::default()
        },
    );

    let current = String::from_utf8(fixture.log_bytes()).expect("the log is utf-8");
    let aged: String = current
        .lines()
        .enumerate()
        .map(|(position, line)| {
            if position == 0 {
                return format!("{line}\n");
            }
            let mut value: serde_json::Value =
                serde_json::from_str(line).expect("every log line is a json object");
            if let Some(failure) = value.pointer_mut("/data/record/failure") {
                if let Some(object) = failure.as_object_mut() {
                    object.remove("detail");
                }
            }
            format!("{value}\n")
        })
        .collect();
    assert!(
        !aged.contains("\"detail\""),
        "the aged log still carries a detail key, so this test is reading the \
         current shape and proving nothing about the older one"
    );
    assert!(
        aged.contains("attempt_finished"),
        "the aged log has no settlement in it, so the field being absent is \
         vacuous"
    );

    let events = TopologyFold::parse_log(aged.as_bytes()).expect(
        "a log written before the detail field existed still parses — if this \
         refuses, the field is not additive and SCHEMA_VERSION had to move",
    );
    let details: Vec<Option<String>> = events
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::AttemptFinished { data } => {
                Some(data.record.failure.as_ref()?.detail.clone())
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        details,
        vec![None],
        "an absent detail key must read back as None; anything else means an \
         older log folds to a different value than it was written with"
    );

    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    crate::workspace_manager::fixture::write_file(&fixture.log(), aged.as_bytes());
    let (outcome, _) = resume_holding(&fixture, &harness, &given);
    let (_recovered, handle) = outcome.expect("a run whose log predates the field still resumes");

    let brief = crate::engine::topology::run::Brief::replay(&handle.events);
    let lines = brief.lines(ALPHA);
    assert_eq!(
        lines.len(),
        1,
        "an older log's failure must still contribute its summary; the brief holds \
         {} line(s): {lines:?}",
        lines.len()
    );
    assert_eq!(
        lines[0].summary, "gate `cargo test` failed: 1 failed",
        "the summary is what an older log preserved and it must reach the next worker"
    );
    assert_eq!(
        lines[0].detail, None,
        "a log that never recorded the tail cannot produce one"
    );
}

fn drive_one_attempt(fixture: &Fixture, runner: &RecordingRunner) -> Vec<String> {
    use crate::engine::topology::run::{RunSeams, TopologyRun};
    use crate::engine::topology::select::Ceiling;

    let harness = harness();
    let (_recovered, handle) =
        resume_with_real_refs(fixture, &harness).expect("the healthy resume completes");

    let mut run = TopologyRun::resumed(handle, fixture.inputs(), Ceiling::unlimited());
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&harness));
    let sleeper = RecordingSleeper::default();
    let manager = fixture.manager();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::erroring();
    let paths = crate::rundir::RunPaths::with_private_root(
        &fixture.repo_root,
        &fixture.started.run_id,
        &fixture.private_root,
    );
    paths.create().expect("the run directories are creatable");
    let plans = crate::engine::assembly::FrozenPlans {
        adapters: &adapters,
        paths: &paths,
        gates: &[],
        pools: &[],
        caps: &[],
        worker_timeout: std::time::Duration::from_secs(300),
        decisions: &[],
    };
    let seams = RunSeams {
        manager: &manager,
        clock: &Frozen,
        sleeper: &sleeper,
        runner,
        adapters: &adapters,
        paths: &paths,
        plans: &plans,
        reviews: &crate::engine::attempt::LegacyReviewPasses,
        input_policy: &crate::engine::attempt::LegacyReviewInputPolicy,
        answers: &crate::interaction::UnattendedAnswers,
        ids: &FixedIds,
        halts_run: false,
    };

    run.step(&seams, &mut hooks)
        .expect("the resumed attempt settles");

    runner
        .requests()
        .into_iter()
        .filter(|request| request.role == crate::runner::ExecutionRole::Implement)
        .map(|request| String::from_utf8_lossy(&request.command.stdin).into_owned())
        .collect()
}
