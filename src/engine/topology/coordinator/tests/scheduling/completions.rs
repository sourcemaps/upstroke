#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;

pub(super) fn stale_duplicate_and_mismatched_completions_are_discarded_with_a_warning_and_counted()
{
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
                        charged: super::forged_charge(),
                    },
                    ToCoordinator::Judged {
                        pipeline: alpha,
                        identity: superseded,
                        outcome: Ok(forged()),
                        charged: super::forged_charge(),
                    },
                    ToCoordinator::Judged {
                        pipeline: PipelineId(999),
                        identity: alpha_identity.clone(),
                        outcome: Ok(forged()),
                        charged: super::forged_charge(),
                    },
                    ToCoordinator::Judged {
                        pipeline: beta,
                        identity: beta_identity,
                        outcome: Ok(forged()),
                        charged: super::forged_charge(),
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
                            charged: super::forged_charge(),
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
                charged: super::forged_charge(),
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

pub(super) fn a_pipelines_completion_naming_another_attempt_of_its_task_is_discarded_and_its_pipeline_kept()
 {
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

pub(super) fn a_pipelines_completion_carrying_another_live_pipelines_identity_is_discarded_and_settles_nothing()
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

pub(super) fn a_pipelines_completion_for_an_identity_the_fold_closed_is_discarded_and_settles_nothing()
 {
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
