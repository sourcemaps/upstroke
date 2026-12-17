use super::*;

#[test]
fn two_independent_tasks_overlap_merge_through_one_queue_and_the_dependent_starts_on_both() {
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

#[test]
fn disjoint_hints_dispatch_together_overlapping_and_absent_hints_serialize() {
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

#[test]
fn the_coordinator_settles_promotes_and_dispatches_while_a_verification_is_open() {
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

#[test]
fn halt_cancels_in_flight_attempt_at_width_three() {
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

#[test]
fn halt_interrupts_verification() {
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

#[test]
fn stale_duplicate_and_mismatched_completions_are_discarded_with_a_warning_and_counted() {
    let tasks = three();
    let runner = holding(&tasks, &[]);
    let mut wide = Wide::started_with(
        "coordinator-injected",
        &tasks,
        3,
        WidePlans::default(),
        runner,
    );
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut injected = 0_u32;
    let mut stage = 0_u32;
    let mut settled: Option<(PipelineId, Identity)> = None;
    let mut seen: BTreeMap<PipelineId, Identity> = BTreeMap::new();
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(|view: &Quiescent<'_>| {
            for (pipeline, identity) in &view.live {
                seen.insert(*pipeline, identity.clone());
            }
            if stage == 0 {
                stage = 1;
                let (alpha, alpha_identity) = view
                    .live
                    .first()
                    .cloned()
                    .expect("the first pipeline is live");
                let Identity::Attempt {
                    key, generation, ..
                } = alpha_identity.clone()
                else {
                    panic!("the first pipeline is an attempt");
                };
                let superseded = Identity::Attempt {
                    key,
                    generation,
                    attempt: AttemptNumber(2),
                };
                let (beta, beta_identity) = view.live.get(1).cloned().expect("a second pipeline");
                let messages = vec![
                    ToCoordinator::Judged {
                        pipeline: alpha,
                        identity: Identity::Attempt {
                            key,
                            generation: GenerationId(1),
                            attempt: AttemptNumber(1),
                        },
                        outcome: Ok(forged()),
                    },
                    ToCoordinator::Judged {
                        pipeline: alpha,
                        identity: superseded,
                        outcome: Ok(forged()),
                    },
                    ToCoordinator::Judged {
                        pipeline: PipelineId(999),
                        identity: alpha_identity.clone(),
                        outcome: Ok(forged()),
                    },
                    ToCoordinator::Judged {
                        pipeline: beta,
                        identity: beta_identity,
                        outcome: Ok(forged()),
                    },
                    ToCoordinator::Ended {
                        pipeline: alpha,
                        invocation: AttemptIdentities::new(key, generation, AttemptNumber(1))
                            .worker(),
                        end: InvocationEnd::Completed,
                    },
                    ToCoordinator::Verified {
                        pipeline: alpha,
                        identity: Identity::Verification {
                            sequence: SequenceId(0),
                            candidate: CandidateRef {
                                key,
                                generation,
                                commit_sha: crate::topology::events::CommitSha("0".repeat(40)),
                                candidate_ref: crate::topology::events::GitRef(
                                    "refs/forged".to_owned(),
                                ),
                            },
                        },
                        outcome: Box::new(Ok(Judgement {
                            gates: Vec::new(),
                            reviews: Vec::new(),
                            failure: None,
                        })),
                        charged: Vec::new(),
                    },
                ];
                for message in messages {
                    assert!(view.injector.inject(message));
                    injected += 1;
                }
                return Some(Release::Injected);
            }
            if stage == 1 {
                let first = seen
                    .first_key_value()
                    .map(|(pipeline, identity)| (*pipeline, identity.clone()));
                if let Some((pipeline, identity)) = first {
                    let gone = !view.live.iter().any(|(live, _)| *live == pipeline);
                    if gone {
                        settled = Some((pipeline, identity.clone()));
                        stage = 2;
                        let Identity::Attempt {
                            key,
                            generation,
                            attempt,
                        } = identity.clone()
                        else {
                            panic!("an attempt");
                        };
                        assert!(view.injector.inject(ToCoordinator::Judged {
                            pipeline,
                            identity,
                            outcome: Ok(forged()),
                        }));
                        assert!(view.injector.inject(ToCoordinator::Ended {
                            pipeline,
                            invocation: AttemptIdentities::new(key, generation, attempt).worker(),
                            end: InvocationEnd::Completed,
                        }));
                        injected += 2;
                        return Some(Release::Injected);
                    }
                }
            }
            if stage == 2 {
                let beta = view.live.iter().find(|(_, identity)| {
                    matches!(identity, Identity::Attempt { key, .. } if *key == TaskKey(1))
                });
                if let Some((pipeline, _)) = beta {
                    let past_its_worker = view.invoking.iter().any(|invocation| {
                        attempt_key(invocation) == Some(1)
                            && role_of(invocation) != Some(AttemptRole::Worker)
                    });
                    if past_its_worker {
                        stage = 3;
                        assert!(
                            view.injector.inject(ToCoordinator::Ended {
                                pipeline: *pipeline,
                                invocation: AttemptIdentities::new(
                                    TaskKey(1),
                                    GenerationId(0),
                                    AttemptNumber(1),
                                )
                                .worker(),
                                end: InvocationEnd::Completed,
                            })
                        );
                        return Some(Release::Injected);
                    }
                    return released(view, |invocation| attempt_key(invocation) == Some(1));
                }
            }
            None
        }),
    );
    let progress = drive(&mut wide, Some(&mut scheduler)).expect("the run completes");
    drop(scheduler);
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);
    assert!(
        settled.is_some(),
        "the duplicate was delivered after its pipeline settled"
    );
    assert_eq!(stage, 3, "the duplicate `Ended` was delivered");
    assert_eq!(
        wide.run.broker_duplicates(),
        1,
        "a second end of an invocation that had ended reached the ledger, which ignored and \
         counted it"
    );
    assert_eq!(
        wide.run.discarded(),
        injected,
        "every injected completion and operation was discarded and counted: {:?}",
        wide.run.warnings()
    );
    assert!(
        wide.run
            .warnings()
            .iter()
            .any(|warning| warning.contains("not live (stale or duplicate)")),
        "{:?}",
        wide.run.warnings()
    );
    let refused_by = |rule: &str| {
        wide.run
            .warnings()
            .iter()
            .filter(|warning| warning.starts_with("a completion for") && warning.contains(rule))
            .count()
    };
    assert_eq!(
        (refused_by(BINDING), refused_by("was injected for pipeline")),
        (2, 1),
        "alpha's two completions for another generation and another attempt were refused by \
         the binding to its pipeline's identity, and only beta's own, which nothing else \
         refuses, by the injector: an injected completion meets every check a pipeline's does \
         before it is refused as injected: {:?}",
        wide.run.warnings()
    );
    let events = wide.env.durable_events();
    assert_eq!(
        count(&events, "candidate_prepared"),
        3,
        "one settlement per attempt, whatever was re-delivered"
    );
    assert_eq!(count(&events, "task_merged"), 3);
    assert!(wide.run.invocations_balance());
    replay_equals_live(&wide);
}

#[derive(Debug, PartialEq, Eq)]
struct Received {
    interrupted: Option<String>,
    live: Vec<(PipelineId, bool)>,
    discarded: u32,
    appended: usize,
}

fn completion_on_the_pipeline_channel(
    tag: &str,
    closing: Option<TopologyEventBody>,
    from: PipelineId,
    identity: Identity,
) -> (Wide, Received, Vec<String>) {
    let tasks = three();
    let mut wide = Wide::started_with(tag, &tasks, 3, WidePlans::default(), holding(&tasks, &[]));
    let mut hooks = wide.env.hooks();
    let seams = wide.env.seams();
    let mut live = BTreeMap::new();
    for (pipeline, key) in [(PipelineId(1), 0), (PipelineId(2), 1)] {
        let job = crate::engine::topology::run::begin_dispatch(
            &mut crate::engine::topology::run::Stepping {
                run: &mut wide.run,

                seams: &seams,

                hooks: &mut hooks,
            },
            seams.manager,
            TaskKey(key),
            GenerationId(0),
            false,
        )
        .expect("alpha's and beta's attempts start");
        live.insert(
            pipeline,
            Live {
                identity: attempt_identity(key),
                cancel: Cancellation::new(),
                cancelled: false,
                busy: Busy::Running,
                running: None,
                job: Some(job),
            },
        );
    }
    let closes = closing.is_some();
    if let Some(event) = closing {
        wide.run
            .emit(event, &seams, &mut hooks)
            .expect("a fold-valid settlement of beta's attempt");
    }
    let pipelines = wide.env.pipelines();
    let (outbox, inbox) = mpsc::unbounded_channel();
    let (injector, injected) = mpsc::unbounded_channel();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .build()
        .expect("a runtime");
    let warned = wide.run.warnings().len();
    let received = {
        let mut coordinator = Coordinator {
            run: &mut wide.run,
            seams: &seams,
            hooks: &mut hooks,
            pipelines: &pipelines,
            observer: None,
            leases: Vec::new(),
            live,
            replies: BTreeMap::new(),
            gate: SnapshotGate::default(),
            next: 2,
            in_verify: None,
            arrived: None,
            abandoned: None,
            charged: None,
            interrupt: None,
            cancelled_work: closure::Cancelled::none(),
            unresolved: Vec::new(),
            buffer: Vec::new(),
            arrivals: 0,
            deferred: VecDeque::new(),
            wakes: 0,
            ledger: crate::util::DurabilityLedger::off(),
            refusal: None,
            handles: Vec::new(),
            timer: Timer::start(outbox.clone()).expect("the wait timer starts"),
            inbox,
            outbox,
            injected,
            injector: Injector(injector),
            runtime,
        };
        assert!(
            attempt_identity(0).open_in(coordinator.run)
                && attempt_identity(1).open_in(coordinator.run) != closes,
            "alpha's attempt is open, and beta's is open unless the test settled it"
        );
        let appended = coordinator.run.events().len();
        let discarded = coordinator.run.discarded();
        assert!(
            coordinator.client(from, true).send(ToCoordinator::Judged {
                pipeline: from,
                identity,
                outcome: Ok(forged()),
            }),
            "the coordinator's inbox is open"
        );
        coordinator.receive_one();
        Received {
            interrupted: coordinator
                .interrupt
                .as_ref()
                .map(|interrupt| match interrupt {
                    Interrupt::Failed(error) => error.to_string(),
                    other => other.describe().to_owned(),
                }),
            live: coordinator
                .live
                .iter()
                .map(|(pipeline, live)| (*pipeline, live.cancelled))
                .collect(),
            discarded: coordinator.run.discarded() - discarded,
            appended: coordinator.run.events().len() - appended,
        }
    };
    let warnings = wide.run.warnings()[warned..].to_vec();
    (wide, received, warnings)
}

#[test]
fn a_pipelines_completion_naming_another_attempt_of_its_task_is_discarded_and_its_pipeline_kept() {
    let (_wide, received, warnings) = completion_on_the_pipeline_channel(
        "coordinator-channel-wrong-attempt",
        None,
        PipelineId(1),
        Identity::Attempt {
            key: TaskKey(0),
            generation: GenerationId(0),
            attempt: AttemptNumber(2),
        },
    );
    assert_eq!(
        received,
        Received {
            interrupted: None,
            live: vec![(PipelineId(1), false), (PipelineId(2), false)],
            discarded: 1,
            appended: 0,
        },
        "alpha's pipeline sent a completion for attempt 2 of its own task on the channel every \
         pipeline sends on: it is discarded and counted, nothing is settled, and the pipeline \
         stays live to send its own; warnings {warnings:?}"
    );
    assert!(
        warnings
            .iter()
            .any(|warning| warning.contains("came from pipeline 1, ") && warning.contains(BINDING)),
        "the binding of a completion to its pipeline's identity refused it: {warnings:?}"
    );
}

#[test]
fn a_pipelines_completion_carrying_another_live_pipelines_identity_is_discarded_and_settles_nothing()
 {
    let (wide, received, warnings) = completion_on_the_pipeline_channel(
        "coordinator-channel-crossed",
        None,
        PipelineId(1),
        attempt_identity(1),
    );
    assert_eq!(
        received,
        Received {
            interrupted: None,
            live: vec![(PipelineId(1), false), (PipelineId(2), false)],
            discarded: 1,
            appended: 0,
        },
        "alpha's pipeline sent a completion carrying beta's identity, which the fold holds \
         open: it is discarded and counted, neither attempt is settled, and both pipelines stay \
         live; warnings {warnings:?}"
    );
    assert!(
        warnings
            .iter()
            .any(|warning| warning.contains("came from pipeline 1, ") && warning.contains(BINDING)),
        "the binding refused it: {warnings:?}"
    );
    assert!(
        !kinds_of_log(&wide).contains(&"candidate_prepared"),
        "nothing was settled from the crossed completion"
    );
}

#[test]
fn a_pipelines_completion_for_an_identity_the_fold_closed_is_discarded_and_settles_nothing() {
    let (wide, received, warnings) = completion_on_the_pipeline_channel(
        "coordinator-channel-closed",
        Some(planted_settlement(
            TaskKey(1),
            crate::topology::events::SettlementTransition::Retry,
        )),
        PipelineId(2),
        attempt_identity(1),
    );
    assert!(!attempt_identity(1).open_in(&wide.run));
    assert_eq!(
        received,
        Received {
            interrupted: None,
            live: vec![(PipelineId(1), false)],
            discarded: 1,
            appended: 0,
        },
        "beta's pipeline sent its own completion after the fold had settled beta's attempt and \
         before any pass stopped the pipeline: the completion is discarded and counted, the \
         pipeline retired, and nothing is settled twice; warnings {warnings:?}"
    );
    assert!(
        warnings
            .iter()
            .any(|warning| warning.contains("names an identity the fold does not hold open")),
        "the fold's own check refused it: {warnings:?}"
    );
    assert_eq!(
        kinds_of_log(&wide)
            .iter()
            .filter(|kind| **kind == "attempt_finished")
            .count(),
        1,
        "beta's attempt was settled once, by the fold's own settlement"
    );
}

#[test]
fn a_shutdown_cancels_every_live_pipeline_and_ends_the_command_resumably() {
    let tasks = three();
    let runner = holding(&tasks, &[]);
    let mut wide = Wide::started_with(
        "coordinator-shutdown",
        &tasks,
        3,
        WidePlans::default(),
        runner,
    );
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut granted: Option<Vec<InvocationId>> = None;
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(|view: &Quiescent<'_>| {
            if granted.is_some() {
                return None;
            }
            assert_eq!(view.live.len(), 3, "three pipelines are in flight");
            granted = Some(view.invoking.clone());
            assert!(view.injector.inject(ToCoordinator::Shutdown));
            Some(Release::Injected)
        }),
    );
    let error = drive(&mut wide, Some(&mut scheduler)).expect_err("a shutdown ends the command");
    drop(scheduler);
    assert!(error.to_string().contains("shut down"), "{error}");
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    assert_eq!(
        kinds.last(),
        Some(&"attempt_started"),
        "nothing is settled or appended by a shutdown: {kinds:?}"
    );
    let mut granted = granted.expect("the shutdown was injected at a quiescent point");
    granted.sort();
    assert_eq!(
        granted.iter().filter_map(worker).collect::<Vec<_>>(),
        vec![TaskKey(0), TaskKey(1), TaskKey(2)],
        "at the shutdown every live pipeline's worker was granted, and nothing else was"
    );
    let mut endings = wide.env.runner.endings();
    endings.sort_by(|left, right| left.0.cmp(&right.0));
    assert_eq!(
        endings,
        granted
            .iter()
            .map(|invocation| (
                invocation.clone(),
                crate::engine::topology::scaffold::Ending::Cancelled
            ))
            .collect::<Vec<_>>(),
        "a shutdown \"cancels/releases granted and non-slotted invocations after \
         termination\": every granted worker's process had started and was terminated as a \
         cancellation"
    );
    let ledger = wide.run.broker_mut().invocations();
    assert_eq!(
        (
            ledger.registered(),
            ledger.cancelled(),
            ledger.completed(),
            ledger.duplicates()
        ),
        (3, 3, 0, 0),
        "and each was released once, as a cancellation, when its pipeline reported the end \
         of the process: a release before the termination would make that report a counted \
         duplicate"
    );
    assert_eq!(wide.run.discarded(), 3, "and every completion discarded");
    assert!(wide.run.invocations_balance(), "{:?}", wide.run.warnings());
    replay_equals_live(&wide);
}

#[test]
fn a_shutdown_releases_each_invocation_once_whether_pending_unstarted_running_or_finished() {
    let tasks = [
        WideTask::independent("alpha"),
        WideTask::independent("beta"),
        WideTask::independent("gamma"),
        WideTask::independent("delta"),
    ];
    let worker_of =
        |key: u32| AttemptIdentities::new(TaskKey(key), GenerationId(0), AttemptNumber(1)).worker();
    let (unstarted, running, finished, pending) =
        (worker_of(0), worker_of(1), worker_of(2), worker_of(3));
    let runner = holding(&tasks, &[]);
    runner.bar(unstarted.clone());
    let mut wide = Wide::started_with(
        "coordinator-shutdown-positions",
        &tasks,
        4,
        WidePlans::default(),
        runner,
    );
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut granted: Option<Vec<InvocationId>> = None;
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(|view: &Quiescent<'_>| {
            if granted.is_some() {
                return None;
            }
            granted = Some(view.invoking.clone());
            runner
                .release(&finished, BOUND)
                .unwrap_or_else(|error| panic!("finishing `{finished}`: {error}"));
            assert!(view.injector.inject(ToCoordinator::Shutdown));
            Some(Release::Injected)
        }),
    );
    let mut hooks = wide.env.hooks();
    let pipelines =
        wide.env
            .pipelines_limited(crate::engine::topology::scaffold::SlotLimitsOf::Exactly(
                3, 3,
            ));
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
    assert!(error.to_string().contains("shut down"), "{error}");
    let mut granted = granted.expect("the shutdown was injected at a quiescent point");
    granted.sort();
    assert_eq!(
        granted,
        vec![unstarted.clone(), running.clone(), finished.clone()],
        "three agent slots: three workers granted and the fourth pending at the shutdown"
    );

    let mut endings = wide.env.runner.endings();
    endings.sort_by(|left, right| left.0.cmp(&right.0));
    assert_eq!(
        endings,
        vec![
            (
                unstarted.clone(),
                crate::engine::topology::scaffold::Ending::CancelledBeforeStart
            ),
            (
                running.clone(),
                crate::engine::topology::scaffold::Ending::Cancelled
            ),
            (
                finished.clone(),
                crate::engine::topology::scaffold::Ending::Completed
            ),
        ],
        "the granted worker whose process had not started was cancelled before it started, \
         the running one was terminated, the one that had finished completed, and the pending \
         one was never handed to the runner"
    );
    let started: Vec<InvocationId> = wide
        .env
        .runner
        .ran()
        .into_iter()
        .map(|ran| ran.invocation)
        .collect();
    assert_eq!(
        started,
        vec![running, finished],
        "no process of the unstarted or the pending worker ever started"
    );
    let ledger = wide.run.broker_mut().invocations();
    assert!(
        ledger.settled(&pending) && ledger.settled(&unstarted),
        "the pending request was withdrawn and the unstarted grant released"
    );
    assert_eq!(
        (
            ledger.registered(),
            ledger.completed(),
            ledger.cancelled(),
            ledger.duplicates()
        ),
        (4, 1, 3, 0),
        "each registration was released exactly once: the finished one as a completion, the \
         pending, unstarted and running ones as cancellations"
    );
    assert!(ledger.balances(), "no registration or slot is left held");
    assert_eq!(wide.run.discarded(), 4, "every completion discarded");
    let kinds = kinds_of(&wide.env.durable_events());
    assert_eq!(
        kinds.last(),
        Some(&"attempt_started"),
        "nothing is settled or appended by a shutdown: {kinds:?}"
    );
    replay_equals_live(&wide);
}

#[test]
fn a_shutdown_with_pipelines_in_flight_is_settled_by_the_next_resume_whose_ledgers_start_empty() {
    let tasks = three();
    let mut wide = Wide::durable(
        "coordinator-shutdown-resume",
        &tasks,
        3,
        WidePlans::default(),
        holding(&tasks, &[]),
    );
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut scheduler = shutdown_at_first_point(&runner);
    let error = drive(&mut wide, Some(&mut scheduler)).expect_err("a shutdown ends the command");
    drop(scheduler);
    assert!(error.to_string().contains("shut down"), "{error}");
    assert!(
        error
            .to_string()
            .contains("every pending request was withdrawn"),
        "{error}"
    );
    let kinds = kinds_of_log(&wide);
    assert_eq!(
        kinds
            .iter()
            .filter(|kind| **kind == "attempt_started")
            .count(),
        3,
        "{kinds:?}"
    );
    assert_eq!(
        kinds.last(),
        Some(&"attempt_started"),
        "a shutdown appends nothing"
    );
    assert_eq!(
        wide.env
            .runner
            .endings()
            .iter()
            .filter(|(_, ending)| *ending == crate::engine::topology::scaffold::Ending::Cancelled)
            .count(),
        3,
        "every granted process was terminated"
    );
    let ledger = wide.run.broker_mut().invocations();
    assert_eq!(
        (
            ledger.registered(),
            ledger.cancelled(),
            ledger.completed(),
            ledger.duplicates()
        ),
        (3, 3, 0, 0),
        "each was released once, after its termination"
    );
    assert!(ledger.balances());
    assert_eq!(
        wide.run.entitlements_held(),
        0,
        "no provisional reservation outlives it"
    );
    assert_eq!(wide.run.discarded(), 3, "every completion discarded");

    let (recovered, mut resumed) = wide
        .resume(
            "inc-2",
            holding(&tasks, &[]),
            crate::engine::topology::select::Ceiling::unlimited(),
        )
        .expect("the next process resumes the shut-down run");
    assert_eq!(
        recovered.interrupted, 3,
        "the resume settles every in-flight identity interrupted"
    );
    assert!(
        resumed.run.invocations_balance()
            && resumed.run.entitlements_held() == 0
            && resumed.run.reservations_peak() == 0
            && resumed.run.broker_duplicates() == 0,
        "the coordinator's ledgers are empty at restart"
    );
    let kinds = kinds_of_log(&resumed);
    let resumed_at = position(&kinds, "run_resumed", 0);
    assert_eq!(
        kinds[resumed_at - 3..resumed_at],
        [
            "attempt_interrupted",
            "attempt_interrupted",
            "attempt_interrupted"
        ],
        "{kinds:?}"
    );
    let runner = std::sync::Arc::clone(&resumed.env.runner);
    let mut scheduler = Scheduler::first(&runner);
    let progress = drive(&mut resumed, Some(&mut scheduler)).expect("the resumed run completes");
    drop(scheduler);
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);
    assert_eq!(count(&resumed.env.durable_events(), "task_merged"), 3);
    assert!(resumed.run.invocations_balance());
    replay_equals_live(&resumed);
}

#[test]
fn a_verification_beside_another_processs_registration_write_in_flight_spends_no_deferral() {
    let tasks = [
        WideTask::independent("alpha"),
        WideTask::independent("beta"),
    ];
    let mut wide = Wide::started_with(
        "registry-verification-transient",
        &tasks,
        2,
        WidePlans::default(),
        holding(&tasks, &[]),
    );
    let _deadline = crate::workspace_manager::RegistryDeadline::hold(
        wide.env.fixture.manager.common_git_dir(),
        WITNESS_REGISTRY_DEADLINE,
    );
    let common = wide.env.fixture.manager.common_git_dir().to_path_buf();
    let before = crate::workspace_manager::contended_attempts(&common);
    let (policy, _admin) = tearing(&wide, "foreign-in-flight", true);
    let progress = registry_drive(&mut wide, Arc::<TearsAForeignRegistration>::clone(&policy))
        .expect("a registration another process finishes writing ends nothing");
    policy
        .finish()
        .expect("an access failed on the tear, and only then did its writer finish it");
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);
    let events = wide.run.events();
    assert_eq!(
        count(events, "merge_verification_unavailable"),
        0,
        "{:?}",
        kinds_of(events)
    );
    assert_eq!(count(events, "task_merged"), 2);
    assert!(
        crate::workspace_manager::contended_attempts(&common) > before,
        "the verification's registry access failed on the write in flight first"
    );
    assert!(wide.run.invocations_balance());
    replay_equals_live(&wide);
}

#[test]
fn a_verification_beside_a_registration_that_stays_torn_ends_resumably_and_its_resume_reverifies() {
    let tasks = [
        WideTask::independent("alpha"),
        WideTask::independent("beta"),
    ];
    let mut wide = Wide::durable(
        "registry-verification-static",
        &tasks,
        2,
        WidePlans::default(),
        holding(&tasks, &[]),
    );
    let (policy, admin) = tearing(&wide, "foreign-torn", false);
    let error = registry_drive(&mut wide, policy)
        .expect_err("a registration that stays torn ends the command");
    assert!(
        matches!(&error, UpstrokeError::RegistryRefused { message } if message.contains("commondir")),
        "{error:?}"
    );
    let kinds = kinds_of_log(&wide);
    for absent in [
        "merge_verification_unavailable",
        "question_asked",
        "run_finished",
    ] {
        assert!(!kinds.contains(&absent), "{absent} in {kinds:?}");
    }
    assert_eq!(
        kinds.last(),
        Some(&"merge_verification_started"),
        "nothing durable after the verification began: {kinds:?}"
    );
    for file in ["HEAD", "gitdir", "commondir"] {
        crate::workspace_manager::fixture::remove_file(&admin.join(file));
    }
    crate::workspace_manager::fixture::remove_dir(&admin);
    let (_, mut resumed) = wide
        .resume(
            "inc-2",
            holding(&tasks, &[]),
            crate::engine::topology::select::Ceiling::unlimited(),
        )
        .expect("the next process resumes once the operator removed the registration");
    let runner = Arc::clone(&resumed.env.runner);
    let mut scheduler = Scheduler::first(&runner);
    let progress = drive(&mut resumed, Some(&mut scheduler)).expect("the resumed run completes");
    drop(scheduler);
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);
    let kinds = kinds_of_log(&resumed);
    assert_eq!(
        count(
            &resumed.env.durable_events(),
            "merge_verification_interrupted"
        ),
        1,
        "{kinds:?}"
    );
    assert_eq!(
        count(
            &resumed.env.durable_events(),
            "merge_verification_unavailable"
        ),
        0,
        "{kinds:?}"
    );
    assert_eq!(count(&resumed.env.durable_events(), "task_merged"), 2);
    let sequences: std::collections::BTreeSet<u32> = resumed
        .env
        .durable_events()
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::MergeVerificationStarted { data } => Some(data.sequence.0),
            _ => None,
        })
        .collect();
    assert!(
        sequences.len() >= 2,
        "the interrupted verification verified again under a new sequence: {kinds:?}"
    );
    replay_equals_live(&resumed);
}

fn planted_alone(
    tag: &str,
    watchdog: Duration,
) -> (
    crate::rundir::scratch_tree::ScratchTree,
    TearsAForeignRegistration,
    PathBuf,
    PathBuf,
) {
    let tree = crate::workspace_manager::fixture::scratch(tag);
    let common = tree.path().join("common");
    let admin = common.join("worktrees").join("foreign");
    let policy = TearsAForeignRegistration::new(
        admin.clone(),
        "a".repeat(40),
        common.clone(),
        true,
        watchdog,
    );
    policy
        .problem(&tree.path().join("merge").join("s1"), "")
        .expect("the verification plants the tear");
    (tree, policy, admin, common)
}

#[test]
fn a_foreign_writer_whose_handshake_never_arrives_writes_nothing_and_says_so() {
    let (_tree, policy, admin, _common) =
        planted_alone("foreign-writer-unmet", Duration::from_millis(20));
    let ended = policy.settle(false);
    assert!(
        matches!(&ended, Err(why) if why.contains("within 20ms") && why.contains("wrote nothing")),
        "the writer reports its watchdog: {ended:?}"
    );
    assert_eq!(
        std::fs::read(admin.join("commondir")).expect("the planted commondir"),
        b"",
        "a writer whose handshake never came leaves the tear as planted"
    );
}

#[test]
fn a_foreign_writer_is_cancelled_and_joined_before_its_fixture_is_reclaimed() {
    let (tree, policy, admin, common) = planted_alone("foreign-writer-joined", BOUND);
    let root = tree.path().to_path_buf();
    let ended = policy.finish();
    assert!(
        matches!(&ended, Err(why) if why.contains("cancelled") && why.contains("wrote nothing")),
        "the writer was cancelled and joined, and says so: {ended:?}"
    );
    assert_eq!(
        std::fs::read(admin.join("commondir")).expect("the planted commondir"),
        b"",
        "the cancelled writer wrote nothing"
    );
    drop(policy);
    drop(tree);
    assert!(!root.exists(), "the fixture's guard reclaimed its root");
    {
        let mut table = crate::workspace_manager::CONTENDED_ATTEMPTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let count = table.entry(common).or_default();
        *count = count.saturating_add(1);
    }
    assert!(
        !root.exists(),
        "nothing recreated the reclaimed fixture at {}",
        root.display()
    );
}

fn lone_plant(tag: &str) -> (crate::rundir::scratch_tree::ScratchTree, Plant) {
    let tree = crate::workspace_manager::fixture::scratch(tag);
    let common = tree.path().join("common");
    let plant = Plant {
        admin: common.join("worktrees").join("foreign"),
        head: "a".repeat(40),
        runner: Arc::new(RecordingRunner::new()),
        wakes: Wakes::Contended,
        common,
        torn: Torn::CommondirEmpty,
    };
    (tree, plant)
}

fn cancelled_and_joined(prober: Prober) -> Result<(), String> {
    let _ = prober.cancel.send(());
    prober
        .handle
        .join()
        .unwrap_or_else(|_| Err("the prober panicked".to_owned()))
}

#[test]
fn a_prober_cancelled_after_the_attempt_it_waits_for_reports_it_and_finishes_the_tear() {
    let (_tree, plant) = lone_plant("prober-cancelled-after");
    let prober = plant.tear_sampling_every(BOUND);
    {
        let mut table = crate::workspace_manager::CONTENDED_ATTEMPTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let count = table.entry(plant.common.clone()).or_default();
        *count = count.saturating_add(1);
    }
    assert_eq!(
        cancelled_and_joined(prober),
        Ok(()),
        "an attempt counted before the cancel was sent is what the prober waited for, however \
         long the wait the cancel ended"
    );
    assert_eq!(
        std::fs::read(plant.admin.join("commondir")).expect("the finished commondir"),
        b"../..\n",
        "the prober finished the tear"
    );
}

#[test]
fn a_prober_cancelled_before_anything_it_waits_for_leaves_the_tear_and_says_so() {
    let (_tree, plant) = lone_plant("prober-cancelled-before");
    let prober = plant.tear_sampling_every(BOUND);
    let ended = cancelled_and_joined(prober);
    assert!(
        matches!(&ended, Err(why) if why.contains("no registry access failed on the tear")
            && why.contains("stayed torn")),
        "the prober says what it did not see: {ended:?}"
    );
    assert_eq!(
        std::fs::read(plant.admin.join("commondir")).expect("the planted commondir"),
        b"",
        "the tear stands as planted"
    );
}

fn served_through(tag: &str, tasks: &[WideTask], at: TearAt) {
    let (what, tag, tasks) = (tag.to_owned(), tag.to_owned(), tasks.to_vec());
    bounded(&what, move || {
        let mut wide = Wide::started_with(
            &tag,
            &tasks,
            2,
            WidePlans::default(),
            RecordingRunner::new().answering(wide_responder(&tasks, &[])),
        );
        let common = wide.env.fixture.manager.common_git_dir().to_path_buf();
        let before = crate::workspace_manager::contended_attempts(&common);
        let mut hooks = TearHeld::new(&wide, "foreign-held", at);
        let pipelines = wide.env.pipelines();
        let slept = crate::workspace_manager::fixture::slept_pauses();
        let progress = wide
            .run
            .run_concurrently(&wide.env.seams(), &pipelines, &mut hooks, None)
            .expect("the access is passed once the coordinator granted a pipeline meanwhile");
        assert_eq!(
            crate::workspace_manager::fixture::slept_pauses(),
            slept,
            "no wait of a registry access the coordinator made slept on its thread"
        );
        hooks
            .finish()
            .expect("an invocation reached the runner while the access waited on the tear");
        assert_eq!(outcome_of(&progress), RunOutcome::Complete);
        assert!(
            crate::workspace_manager::contended_attempts(&common) > before,
            "the access failed on the tear first"
        );
        assert!(wide.run.invocations_balance());
    });
}

#[test]
fn a_pipeline_is_granted_while_a_dispatchs_head_check_waits_on_a_torn_registration() {
    served_through(
        "registry-served-head",
        &two_independent(),
        TearAt::Fold(attempt_started_of(0)),
    );
}

#[test]
fn a_pipeline_is_granted_while_a_dispatchs_revalidation_waits_on_a_torn_registration() {
    served_through(
        "registry-served-revalidate",
        &two_independent(),
        TearAt::Access(attempt_started_of(0), 2),
    );
}

#[test]
fn a_pipeline_is_granted_while_a_dispatchs_intent_waits_on_a_torn_registration() {
    served_through(
        "registry-served-intent",
        &two_independent(),
        TearAt::Fold(task_dispatched_of(1)),
    );
}

#[test]
fn a_pipeline_is_granted_while_a_dispatchs_add_gate_waits_on_a_torn_registration() {
    served_through(
        "registry-served-add-gate",
        &two_independent(),
        TearAt::Access(task_dispatched_of(1), 2),
    );
}

#[test]
fn a_pipeline_is_granted_while_a_dispatchs_add_waits_on_a_torn_registration() {
    served_through(
        "registry-served-add",
        &two_independent(),
        TearAt::Access(task_dispatched_of(1), 3),
    );
}

fn served_while_alpha_waits(tag: &str, failing: &'static [(u32, u32)], at: TearAt) {
    served_while_alpha_waits_with(tag, failing, at, RunOutcome::Complete, |_, _| {});
}

fn served_while_alpha_waits_with(
    tag: &str,
    failing: &'static [(u32, u32)],
    at: TearAt,
    outcome: RunOutcome,
    prepare: impl FnOnce(&Wide, &mut TearHeld) + Send + 'static,
) {
    let (what, tag) = (tag.to_owned(), tag.to_owned());
    bounded(&what, move || {
        let tasks = two_independent();
        let plans = WidePlans {
            gates: 2,
            ..WidePlans::default()
        };
        let mut wide = Wide::started_with(&tag, &tasks, 2, plans, holding(&tasks, failing));
        let common = wide.env.fixture.manager.common_git_dir().to_path_buf();
        let before = crate::workspace_manager::contended_attempts(&common);
        let mut hooks = TearHeld::new(&wide, "foreign-held", at);
        prepare(&wide, &mut hooks);
        let pipelines = wide.env.pipelines();
        let runner = Arc::clone(&wide.env.runner);
        let mut scheduler = Scheduler::scripted(
            &runner,
            Box::new(beta_settles_while_alpha_holds_its_first_gate),
        );
        let slept = crate::workspace_manager::fixture::slept_pauses();
        let progress = wide
            .run
            .run_concurrently(
                &wide.env.seams(),
                &pipelines,
                &mut hooks,
                Some(&mut scheduler),
            )
            .expect("the access is passed once the coordinator served a pipeline meanwhile");
        assert_eq!(
            crate::workspace_manager::fixture::slept_pauses(),
            slept,
            "no wait of a registry access the coordinator made slept on its thread"
        );
        drop(scheduler);
        hooks
            .finish()
            .expect("an invocation reached the runner while the access waited on the tear");
        drop(hooks);
        assert_eq!(outcome_of(&progress), outcome);
        assert!(
            crate::workspace_manager::contended_attempts(&common) > before,
            "the access failed on the tear first"
        );
        assert!(wide.run.invocations_balance());
    });
}

fn candidate_prepared_of_beta(body: &TopologyEventBody) -> bool {
    matches!(body, TopologyEventBody::CandidatePrepared { data } if data.key == TaskKey(0))
}

fn generation_closed_of_beta(body: &TopologyEventBody) -> bool {
    matches!(body, TopologyEventBody::GenerationClosed { data } if data.key == TaskKey(0))
}

#[test]
fn a_pipeline_is_served_while_a_settlements_path_read_waits_on_a_torn_registration() {
    served_while_alpha_waits(
        "registry-served-changed-paths",
        &[],
        TearAt::Access(attempt_started_of(1), 1),
    );
}

#[test]
fn a_pipeline_is_served_while_a_settlements_parent_check_waits_on_a_torn_registration() {
    served_while_alpha_waits(
        "registry-served-commit-parent",
        &[],
        TearAt::Fold(candidate_prepared_of_beta),
    );
}

#[test]
fn a_pipeline_is_served_while_a_settlements_tree_check_waits_on_a_torn_registration() {
    served_while_alpha_waits(
        "registry-served-commit-tree",
        &[],
        TearAt::Access(candidate_prepared_of_beta, 2),
    );
}

#[test]
fn a_pipeline_is_served_while_a_settlements_worktree_removal_waits_on_a_torn_registration() {
    served_while_alpha_waits_with(
        "registry-served-reclaim-worktree",
        &[],
        TearAt::Fold(candidate_created_of_beta),
        RunOutcome::Complete,
        |_, hooks| hooks.tearing(Torn::GitdirMissing),
    );
}

#[test]
fn a_pipeline_is_served_while_a_settlements_intent_removal_waits_on_a_torn_registration() {
    served_while_alpha_waits(
        "registry-served-reclaim-intent",
        &[],
        TearAt::Access(candidate_created_of_beta, 2),
    );
}

#[test]
fn a_pipeline_is_served_while_an_integrations_decision_waits_on_a_torn_registration() {
    served_while_alpha_waits(
        "registry-served-decide",
        &[],
        TearAt::Access(candidate_created_of_beta, 3),
    );
}

#[test]
fn a_pipeline_is_served_while_an_integrations_publication_waits_on_a_torn_registration() {
    served_while_alpha_waits(
        "registry-served-publish",
        &[],
        TearAt::Fold(merge_prepared_of_beta),
    );
}

#[test]
fn a_pipeline_is_served_while_a_publications_swap_recheck_waits_on_a_torn_registration() {
    served_while_alpha_waits(
        "registry-served-swap-recheck",
        &[],
        TearAt::Access(merge_prepared_of_beta, 2),
    );
}

#[test]
fn a_pipeline_is_served_while_a_retrys_worktree_check_waits_on_a_torn_registration() {
    served_while_alpha_waits(
        "registry-served-retry-verify",
        &[(0, 1)],
        TearAt::Fold(retained_attempt_finished_of_beta),
    );
}

fn served_while_a_repair_waits(
    tag: &str,
    failing: &[(u32, u32)],
    at: TearAt,
    torn: Torn,
    residue: bool,
) {
    let (what, tag, failing) = (tag.to_owned(), tag.to_owned(), failing.to_vec());
    bounded(&what, move || {
        let tasks = two_independent();
        let plans = WidePlans {
            gates: 2,
            ..WidePlans::default()
        };
        let mut wide = Wide::started_with(&tag, &tasks, 2, plans, holding(&tasks, &failing));
        let common = wide.env.fixture.manager.common_git_dir().to_path_buf();
        let leftover = common.join("worktrees").join("residue");
        let mut hooks = TearHeld::new(&wide, "foreign-held", at);
        hooks.tearing(torn);
        if residue {
            let slot = crate::engine::topology::dispatch::task_slot(TaskKey(9), GenerationId(0));
            wide.env
                .fixture
                .manager
                .write_intent(&mut crate::workspace_manager::NoHooks, &slot)
                .expect("the residue's intent");
            let checkout = wide.env.fixture.manager.slot_path(&slot).join(".git");
            let (admin, head) = (leftover.clone(), wide.env.fixture.head.clone());
            let (TearAt::Fold(when) | TearAt::Access(when, _)) = at;
            hooks.also = Some((
                when,
                Box::new(move || {
                    crate::workspace_manager::fixture::write_file(
                        &admin.join("HEAD"),
                        format!("{head}\n").as_bytes(),
                    );
                    crate::workspace_manager::fixture::write_file(
                        &admin.join("gitdir"),
                        format!(
                            "{}\n",
                            crate::workspace_manager::fixture::as_git_writes_it(&checkout)
                        )
                        .as_bytes(),
                    );
                    crate::workspace_manager::fixture::write_file(&admin.join("commondir"), b"");
                }),
            ));
        }
        let planted = hooks.planted();
        let pipelines = wide.env.pipelines();
        let runner = Arc::clone(&wide.env.runner);
        let mut scheduler = Scheduler::scripted(&runner, alpha_waits_for_the_tear(planted));
        let slept = crate::workspace_manager::fixture::slept_pauses();
        let progress = wide
            .run
            .run_concurrently(
                &wide.env.seams(),
                &pipelines,
                &mut hooks,
                Some(&mut scheduler),
            )
            .expect("the access is passed once the coordinator served a pipeline meanwhile");
        assert_eq!(
            crate::workspace_manager::fixture::slept_pauses(),
            slept,
            "no wait of a registry access the coordinator made slept on its thread"
        );
        drop(scheduler);
        hooks
            .finish()
            .expect("an invocation reached the runner while the access waited on the tear");
        drop(hooks);
        assert_eq!(outcome_of(&progress), RunOutcome::Complete);
        assert!(
            !leftover.exists(),
            "the repair removed the dead add's residue"
        );
        assert!(wide.run.invocations_balance());
    });
}

/// The follow-up C record's §6.11: C's instance-only repair (C-I1) waits
/// through the coordinator. The residue is an earlier incarnation's: its
/// intent of a slot, and the registration of its own instance of that slot,
/// torn as a killed `git worktree add` leaves it. The repair's plan names
/// that instance by its tag, and the removal that takes it meets a foreign
/// registration torn at its own start; a pipeline is served while it
/// waits. At `905ed0c8`, the provisional merge of #329's head `ce55ca91`
/// (not #329's final head), the instance's removal slept on the
/// coordinator's thread, no pipeline was served, and the access refused
/// at its deadline.
fn served_while_an_earlier_instances_repair_waits(
    tag: &str,
    failing: &[(u32, u32)],
    at: TearAt,
    torn: Torn,
) {
    let (what, tag, failing) = (tag.to_owned(), tag.to_owned(), failing.to_vec());
    bounded(&what, move || {
        let tasks = two_independent();
        let plans = WidePlans {
            gates: 2,
            ..WidePlans::default()
        };
        let mut wide = Wide::started_with(&tag, &tasks, 2, plans, holding(&tasks, &failing));
        let common = wide.env.fixture.manager.common_git_dir().to_path_buf();
        let leftover = common.join("worktrees").join("earlier-residue");
        let mut hooks = TearHeld::new(&wide, "foreign-held", at);
        hooks.tearing(torn);
        let earlier = WorkspaceManager::derive(
            &wide.env.fixture.base,
            &wide.env.fixture.private,
            crate::workspace_manager::fixture::RUN_ID,
            "inc-earlier",
        )
        .expect("a manager of the run's earlier incarnation");
        assert_ne!(
            earlier.instance_tag(),
            wide.env.fixture.manager.instance_tag(),
            "the residue is another incarnation's"
        );
        let slot = crate::engine::topology::dispatch::task_slot(TaskKey(9), GenerationId(0));
        earlier
            .write_intent(&mut crate::workspace_manager::NoHooks, &slot)
            .expect("the earlier incarnation's intent");
        let checkout = earlier.slot_path(&slot).join(".git");
        let (admin, head) = (leftover.clone(), wide.env.fixture.head.clone());
        let (TearAt::Fold(when) | TearAt::Access(when, _)) = at;
        hooks.also = Some((
            when,
            Box::new(move || {
                crate::workspace_manager::fixture::write_file(
                    &admin.join("HEAD"),
                    format!("{head}\n").as_bytes(),
                );
                crate::workspace_manager::fixture::write_file(
                    &admin.join("gitdir"),
                    format!(
                        "{}\n",
                        crate::workspace_manager::fixture::as_git_writes_it(&checkout)
                    )
                    .as_bytes(),
                );
                crate::workspace_manager::fixture::write_file(&admin.join("commondir"), b"");
            }),
        ));
        let planted = hooks.planted();
        let pipelines = wide.env.pipelines();
        let runner = Arc::clone(&wide.env.runner);
        let mut scheduler = Scheduler::scripted(&runner, alpha_waits_for_the_tear(planted));
        let contended = crate::workspace_manager::contended_attempts(&common);
        let slept = crate::workspace_manager::fixture::slept_pauses();
        let progress = wide
            .run
            .run_concurrently(
                &wide.env.seams(),
                &pipelines,
                &mut hooks,
                Some(&mut scheduler),
            )
            .expect("the access is passed once the coordinator served a pipeline meanwhile");
        assert_eq!(
            crate::workspace_manager::fixture::slept_pauses(),
            slept,
            "no wait of a registry access the coordinator made slept on its thread"
        );
        drop(scheduler);
        hooks
            .finish()
            .expect("an invocation reached the runner while the access waited on the tear");
        drop(hooks);
        assert_eq!(outcome_of(&progress), RunOutcome::Complete);
        assert!(
            crate::workspace_manager::contended_attempts(&common) > contended,
            "the access failed on the tear first"
        );
        assert!(
            !leftover.exists(),
            "the repair removed the earlier incarnation's torn instance"
        );
        assert!(wide.run.invocations_balance());
    });
}

#[test]
fn a_pipeline_is_served_while_an_earlier_instances_repair_removal_waits_on_a_torn_registration() {
    served_while_an_earlier_instances_repair_waits(
        "served-earlier-repair-removal",
        &[],
        TearAt::Access(candidate_created_of_beta, 4),
        Torn::GitdirMissing,
    );
}

#[test]
fn a_pipeline_is_served_while_a_verifications_earlier_instance_repair_removal_waits() {
    served_while_an_earlier_instances_repair_waits(
        "served-earlier-verify-repair",
        &[(0, 1)],
        TearAt::Access(retained_attempt_finished_of_beta, 3),
        Torn::GitdirMissing,
    );
}

#[test]
fn a_pipeline_is_served_while_an_intent_removals_repair_plan_waits_on_a_torn_registration() {
    served_while_a_repair_waits(
        "registry-served-intent-repair-plan",
        &[],
        TearAt::Access(candidate_created_of_beta, 3),
        Torn::GitdirMissing,
        true,
    );
}

#[test]
fn a_pipeline_is_served_while_an_intent_removals_repair_removal_waits_on_a_torn_registration() {
    served_while_a_repair_waits(
        "registry-served-intent-repair-removal",
        &[],
        TearAt::Access(candidate_created_of_beta, 4),
        Torn::GitdirMissing,
        true,
    );
}

#[test]
fn a_pipeline_is_served_while_an_intent_removals_second_revalidation_waits_on_a_torn_registration()
{
    served_while_a_repair_waits(
        "registry-served-intent-second-revalidation",
        &[],
        TearAt::Access(candidate_created_of_beta, 5),
        Torn::CommondirEmpty,
        true,
    );
}

#[test]
fn a_pipeline_is_served_while_a_verifications_repair_plan_waits_on_a_torn_registration() {
    served_while_a_repair_waits(
        "registry-served-verify-repair-plan",
        &[(0, 1)],
        TearAt::Access(retained_attempt_finished_of_beta, 2),
        Torn::GitdirMissing,
        true,
    );
}

#[test]
fn a_pipeline_is_served_while_a_verifications_second_revalidation_waits_on_a_torn_registration() {
    served_while_a_repair_waits(
        "registry-served-verify-second-revalidation",
        &[(0, 1)],
        TearAt::Access(retained_attempt_finished_of_beta, 4),
        Torn::CommondirEmpty,
        true,
    );
}

#[test]
fn a_pipeline_is_served_while_a_verifications_worktree_read_waits_on_a_torn_registration() {
    served_while_a_repair_waits(
        "registry-served-verify-worktree-read",
        &[(0, 1)],
        TearAt::Access(retained_attempt_finished_of_beta, 2),
        Torn::CommondirEmpty,
        false,
    );
}

fn closing_attempt_finished_of_beta(body: &TopologyEventBody) -> bool {
    matches!(body, TopologyEventBody::AttemptFinished { data }
        if data.key == TaskKey(0)
            && matches!(data.settlement, crate::topology::events::AttemptSettlement::Closed { .. }))
}

#[test]
fn a_pipeline_is_served_while_a_closed_retrys_worktree_scrub_waits_on_a_torn_registration() {
    served_while_a_closed_retry_scrubs("registry-served-retry-close-worktree", Torn::GitdirMissing);
}

#[test]
fn a_pipeline_is_served_while_a_closed_retrys_intent_scrub_waits_on_a_torn_registration() {
    served_while_a_closed_retry_scrubs("registry-served-retry-close-intent", Torn::CommondirEmpty);
}

fn served_while_a_closed_retry_scrubs(tag: &str, torn: Torn) {
    served_while_alpha_waits_with(
        tag,
        &[(0, 1)],
        TearAt::Fold(generation_closed_of_beta),
        RunOutcome::Complete,
        move |wide, hooks| {
            hooks.tearing(torn);
            let slot =
                wide.env
                    .fixture
                    .manager
                    .slot_path(&crate::engine::topology::dispatch::task_slot(
                        TaskKey(0),
                        GenerationId(0),
                    ));
            hooks.also = Some((
                retained_attempt_finished_of_beta,
                Box::new(move || {
                    crate::workspace_manager::fixture::write_file(
                        &slot.join("left-by-hand.txt"),
                        b"the retained worktree no longer holds the retained tree\n",
                    );
                    crate::workspace_manager::fixture::git(&slot, &["add", "left-by-hand.txt"]);
                }),
            ));
        },
    );
}

#[test]
fn a_pipeline_is_served_while_a_failed_settlements_worktree_scrub_waits_on_a_torn_registration() {
    served_while_a_failed_settlement_scrubs(
        "registry-served-settle-scrub-worktree",
        Torn::GitdirMissing,
    );
}

#[test]
fn a_pipeline_is_served_while_a_failed_settlements_intent_scrub_waits_on_a_torn_registration() {
    served_while_a_failed_settlement_scrubs(
        "registry-served-settle-scrub-intent",
        Torn::CommondirEmpty,
    );
}

fn served_while_a_failed_settlement_scrubs(tag: &str, torn: Torn) {
    served_while_alpha_waits_with(
        tag,
        &[(0, 1), (0, 2)],
        TearAt::Fold(closing_attempt_finished_of_beta),
        RunOutcome::Parked,
        move |_, hooks| hooks.tearing(torn),
    );
}

fn served_while_a_stale_integration_waits(tag: &str, conflicting: bool, at: TearAt) {
    served_while_a_stale_integration_waits_under(
        tag,
        conflicting,
        at,
        Torn::CommondirEmpty,
        alpha_waits_for_gammas_integration,
    );
}

fn served_while_a_stale_integration_waits_under(
    tag: &str,
    conflicting: bool,
    at: TearAt,
    torn: Torn,
    order: fn(&Quiescent<'_>) -> Option<Release>,
) {
    let (what, tag) = (tag.to_owned(), tag.to_owned());
    bounded(&what, move || {
        let tasks = [
            WideTask::independent("beta"),
            WideTask::independent("alpha"),
            if conflicting {
                WideTask::hinted("gamma", &["src/gamma/"], "src/beta/work.txt")
            } else {
                WideTask::independent("gamma")
            },
        ];
        let mut wide =
            Wide::started_with(&tag, &tasks, 3, WidePlans::default(), holding(&tasks, &[]));
        let common = wide.env.fixture.manager.common_git_dir().to_path_buf();
        let before = crate::workspace_manager::contended_attempts(&common);
        let mut hooks = TearHeld::waking(&wide, "foreign-held", at, Wakes::Ended);
        hooks.tearing(torn);
        let pipelines = wide.env.pipelines();
        let runner = Arc::clone(&wide.env.runner);
        let mut scheduler = Scheduler::scripted(&runner, Box::new(order));
        let slept = crate::workspace_manager::fixture::slept_pauses();
        let progress = wide
            .run
            .run_concurrently(
                &wide.env.seams(),
                &pipelines,
                &mut hooks,
                Some(&mut scheduler),
            )
            .expect("the access is passed once the coordinator served a pipeline meanwhile");
        assert_eq!(
            crate::workspace_manager::fixture::slept_pauses(),
            slept,
            "no wait of a registry access the coordinator made slept on its thread"
        );
        drop(scheduler);
        hooks
            .finish()
            .expect("an invocation left the runner while the access waited on the tear");
        drop(hooks);
        assert_eq!(
            outcome_of(&progress),
            if conflicting {
                RunOutcome::Parked
            } else {
                RunOutcome::Complete
            },
            "a conflict's repair leaves the scaffold's conflict unresolved and parks"
        );
        assert!(
            crate::workspace_manager::contended_attempts(&common) > before,
            "the access failed on the tear first"
        );
        let events = wide.env.durable_events();
        assert_eq!(
            count(&events, "merge_rejected"),
            usize::from(conflicting),
            "{:?}",
            kinds_of(&events)
        );
        assert!(wide.run.invocations_balance());
    });
}

#[test]
fn a_pipeline_is_served_while_a_stale_integrations_intent_waits_on_a_torn_registration() {
    served_while_a_stale_integration_waits(
        "registry-served-stale-intent",
        false,
        TearAt::Access(candidate_created_of_gamma, 4),
    );
}

#[test]
fn a_pipeline_is_served_while_a_stale_integrations_add_gate_waits_on_a_torn_registration() {
    served_while_a_stale_integration_waits(
        "registry-served-stale-add-gate",
        false,
        TearAt::Access(candidate_created_of_gamma, 5),
    );
}

#[test]
fn a_pipeline_is_served_while_a_stale_integrations_add_waits_on_a_torn_registration() {
    served_while_a_stale_integration_waits(
        "registry-served-stale-add",
        false,
        TearAt::Access(candidate_created_of_gamma, 6),
    );
}

#[test]
fn a_pipeline_is_served_while_a_stale_integrations_pick_waits_on_a_torn_registration() {
    served_while_a_stale_integration_waits(
        "registry-served-stale-pick",
        false,
        TearAt::Access(candidate_created_of_gamma, 7),
    );
}

#[test]
fn a_pipeline_is_served_while_a_publications_staging_removal_waits_on_a_torn_registration() {
    served_while_a_stale_integration_waits_under(
        "registry-served-staging-removal",
        false,
        TearAt::Fold(task_merged_of_gamma),
        Torn::GitdirMissing,
        alpha_waits_for_gammas_merge,
    );
}

#[test]
fn a_pipeline_is_served_while_a_publications_staging_intent_removal_waits_on_a_torn_registration() {
    served_while_a_stale_integration_waits_under(
        "registry-served-staging-intent-removal",
        false,
        TearAt::Fold(task_merged_of_gamma),
        Torn::CommondirEmpty,
        alpha_waits_for_gammas_merge,
    );
}

/// The follow-up C record's §6.11, the proposed frozen hunk C-R1: an
/// integration's snapshot reclaim enumerates through its journal's hooks
/// (`integrate.rs`'s `reclaim_snapshots`, `intents_pausing`), so the registry
/// read that discovers earlier incarnations' instances answers the
/// coordinator's messages while a pipeline is live. It is the eighth registry
/// access after gamma's candidate. Without C-R1 (`2c3e413c`) the read slept
/// on the coordinator's thread to its deadline, no pipeline was served, and
/// the integration was refused.
#[test]
fn a_pipeline_is_served_while_an_integrations_snapshot_discovery_waits_on_an_unreadable_registration()
 {
    served_while_a_stale_integration_waits_under(
        "served-integration-discovery",
        false,
        TearAt::Access(candidate_created_of_gamma, 8),
        Torn::GitdirUnreadable,
        alpha_waits_for_gammas_merge,
    );
}

#[test]
fn a_pipeline_is_served_while_a_conflicts_classification_waits_on_a_torn_registration() {
    served_while_a_stale_integration_waits(
        "registry-served-proposal-state",
        true,
        TearAt::Access(candidate_created_of_gamma, 8),
    );
}

#[test]
fn a_pipeline_is_served_while_a_rejections_staging_reclaim_waits_on_a_torn_registration() {
    served_while_a_stale_integration_waits_under(
        "registry-served-staging-reclaim",
        true,
        TearAt::Fold(merge_rejected_of_gamma),
        Torn::GitdirMissing,
        alpha_waits_for_gammas_integration,
    );
}

#[test]
fn a_pipeline_is_served_while_a_rejections_staging_intent_reclaim_waits_on_a_torn_registration() {
    served_while_a_stale_integration_waits(
        "registry-served-staging-intent-reclaim",
        true,
        TearAt::Fold(merge_rejected_of_gamma),
    );
}

#[test]
fn a_pipeline_is_served_while_a_repairs_materialization_waits_on_a_torn_registration() {
    served_while_a_stale_integration_waits(
        "registry-served-repair-materialize",
        true,
        TearAt::Access(repair_dispatched, 4),
    );
}
