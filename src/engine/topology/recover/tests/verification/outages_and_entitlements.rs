#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(in super::super) fn run_a_gate_spawn_failure_during_integration_verification_defers_inside_max_defers()
 {
    let fixture = Fixture::two_tasks("gate-spawn-outage");
    plant_stale_verification(&fixture);
    let driven = drive(
        &fixture,
        &DriveSeams {
            gate_fails: Some(crate::error::ProcessFate::NeverStarted),
            ..DriveSeams::default()
        },
        5,
    );
    let shapes: Vec<String> = driven
        .progress
        .iter()
        .map(|step| match step {
            Ok(Progress::Unavailable {
                parked, sequence, ..
            }) => {
                format!("unavailable(s{}, parked={parked})", sequence.0)
            }
            Ok(Progress::Waited { .. }) => "waited".to_owned(),
            other => format!("{other:?}"),
        })
        .collect();
    assert_eq!(
        shapes,
        vec![
            "unavailable(s2, parked=false)",
            "waited",
            "unavailable(s3, parked=false)",
            "waited",
            "unavailable(s4, parked=true)",
        ],
        "each outage deferred inside the allowance and the third parked at it"
    );
    let terminals = unavailable_terminals(&driven.log);
    assert_eq!(terminals.len(), 3);
    for (index, terminal) in terminals.iter().enumerate() {
        assert!(
            matches!(
                terminal.cause,
                crate::topology::events::UnavailableCause::Infrastructure {
                    kind: crate::topology::events::InfrastructureKind::RunnerSpawnFailure
                }
            ),
            "terminal {index} names the runner: {:?}",
            terminal.cause
        );
    }
    assert!(matches!(
        terminals[0].outcome,
        crate::topology::events::UnavailableOutcome::Deferred { defers: 1 }
    ));
    assert!(matches!(
        terminals[1].outcome,
        crate::topology::events::UnavailableOutcome::Deferred { defers: 2 }
    ));
    let crate::topology::events::UnavailableOutcome::Parked { question } = &terminals[2].outcome
    else {
        panic!("the third outage parks: {:?}", terminals[2].outcome);
    };
    assert!(
        question.context.contains("missing-gate-executable"),
        "the park question carries what the Runner reported: {}",
        question.context
    );
    assert!(
        fixture.manager().intents().expect("intents").is_empty(),
        "every sequence's staging and snapshots were reclaimed at its terminal"
    );
    assert!(
        fixture
            .manager()
            .refs_under(&format!(
                "{}/{RUN_ID}/prepared/",
                crate::engine::topology::candidate::RUN_REF_ROOT
            ))
            .expect("refs")
            .is_empty(),
        "every sequence's pin was deleted at its terminal"
    );
    assert!(
        driven.invocations_balance && driven.entitlements_held == 0,
        "the failed invocations were cancelled and both entitlements released"
    );
}

pub(in super::super) fn run_a_lost_gate_container_is_reclaimed_by_the_next_resume_before_the_verification_is_settled()
 {
    use crate::topology::effects::ContainerSite;

    let fixture = Fixture::two_tasks("lost-gate-reclaimed");
    plant_stale_verification(&fixture);
    let fake = runtime_holding_the_record();
    for op in RUNTIME_LOST_MID_GATE {
        fake.set_unreachable(op);
    }
    let runner = production_container_runner(&fixture, &fake);
    let driven = drive_with(
        &fixture,
        &DriveSeams::default(),
        1,
        &runner,
        &mut HarnessTopologyHooks::new(harness()),
    );
    assert!(
        driven.progress.first().is_some_and(Result::is_err),
        "the command ended resumably: {:?}",
        driven.progress
    );
    let after_loss = fixture.log_bytes();
    let survivor = fake.container_names();
    assert_eq!(survivor.len(), 1);

    let refused = message(
        &resume_as(
            &fixture,
            "resumer-2",
            &fake,
            &mut HarnessTopologyHooks::new(harness()),
        )
        .expect_err("a resume cannot reclaim the container while the runtime is unreachable"),
    );
    assert_eq!(
        fixture.log_bytes(),
        after_loss,
        "the refusal appended nothing: {refused}"
    );
    assert_eq!(
        fake.container_names(),
        survivor,
        "and touched no container: {refused}"
    );

    for op in RUNTIME_LOST_MID_GATE {
        fake.set_reachable(op);
    }
    let recovery = harness();
    let (_, handle) = resume_as(
        &fixture,
        "resumer-2",
        &fake,
        &mut HarnessTopologyHooks::new(Arc::clone(&recovery)),
    )
    .expect("with the runtime back the resume converges");
    assert!(
        fake.container_names().is_empty(),
        "the census reclaimed the earlier incarnation's container"
    );
    assert_eq!(
        interrupted_sequences(&fixture),
        vec![1, 2],
        "the lost verification was settled interrupted after the planted one"
    );
    let stopped = first_observation(&recovery, EffectSiteId::Container(ContainerSite::Stop))
        .expect("the container was stopped through its funnel");
    let appended = first_observation(&recovery, EffectSiteId::Event(EventSite::Append))
        .expect("the interrupted terminal was appended");
    assert!(
        stopped < appended,
        "the container was reclaimed (at {stopped}) before any recovery event (at {appended})"
    );
    assert!(
        snapshot_intents(&fixture).is_empty(),
        "the snapshot left after the terminal, once nothing could be running in it"
    );
    assert_log_replays_twice_equal(&fixture, Some(&handle.fold), "after the resume");
    drop(handle);

    let driven = drive(&fixture, &DriveSeams::default(), 1);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Integrated {
                key: ALPHA,
                sequence: crate::topology::events::SequenceId(3),
                ..
            }))
        ),
        "the candidate re-verifies and publishes under the next sequence: {:?}",
        driven.progress
    );
}

pub(in super::super) fn run_repeated_container_launch_outages_before_start_consume_defers_through_the_production_runner()
 {
    use crate::runner::container::ContainerHooks;
    use crate::runner::container::runtime::RuntimeOp;
    use crate::topology::effects::ContainerSite;

    struct RuntimeLostAtCreate {
        fake: FakeRuntime,
        trace: ContainerTrace,
    }

    impl ContainerHooks for RuntimeLostAtCreate {
        fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
            if site == EffectSiteId::Container(ContainerSite::Create) && phase == HookPhase::Before
            {
                for op in [RuntimeOp::Create, RuntimeOp::Stop, RuntimeOp::Remove] {
                    self.fake.set_unreachable(op);
                }
            }
            Injection::Proceed
        }

        fn trace(&self) -> ContainerTrace {
            self.trace.clone()
        }
    }

    let fixture = Fixture::two_tasks("container-launch-outages");
    plant_stale_verification(&fixture);
    let fake = runtime_holding_the_record();
    let mut shapes = Vec::new();
    for (restart, incarnation) in ["resumer-1", "resumer-2", "resumer-3"]
        .into_iter()
        .enumerate()
    {
        for op in [RuntimeOp::Create, RuntimeOp::Stop, RuntimeOp::Remove] {
            fake.set_reachable(op);
        }
        let runner = production_container_runner(&fixture, &fake).with_hooks(Box::new(
            RuntimeLostAtCreate {
                fake: fake.clone(),
                trace: ContainerTrace::default(),
            },
        ));
        let driven = drive_as(
            &fixture,
            incarnation,
            &fake,
            &DriveSeams::default(),
            1,
            &runner,
            &mut HarnessTopologyHooks::new(harness()),
        );
        shapes.push(match driven.progress.first() {
            Some(Ok(Progress::Unavailable {
                parked, sequence, ..
            })) => format!("unavailable(s{}, parked={parked})", sequence.0),
            other => format!("restart {restart}: {other:?}"),
        });
        assert!(
            fake.container_names().is_empty(),
            "restart {restart}: no container exists after an outage before start"
        );
        assert!(
            driven.entitlements_held == 0 && driven.invocations_balance,
            "restart {restart}: the terminal released the sequence's holdings"
        );
    }
    assert_eq!(
        shapes,
        vec![
            "unavailable(s2, parked=false)",
            "unavailable(s3, parked=false)",
            "unavailable(s4, parked=true)",
        ],
        "each observed pre-start outage consumed a defer and the third parked at the limit"
    );
    assert!(
        !fake.calls().contains(&RuntimeOp::Start),
        "no gate process was ever started: {:?}",
        fake.calls()
    );
    let terminals = unavailable_terminals(
        &TopologyFold::parse_log(&fixture.log_bytes()).expect("the log parses"),
    );
    assert_eq!(terminals.len(), 3);
    for (index, terminal) in terminals.iter().enumerate() {
        assert!(
            matches!(
                terminal.cause,
                crate::topology::events::UnavailableCause::Infrastructure {
                    kind: crate::topology::events::InfrastructureKind::RunnerSpawnFailure
                }
            ),
            "terminal {index} is the spawn failure it was: {:?}",
            terminal.cause
        );
    }
    assert!(matches!(
        terminals[0].outcome,
        crate::topology::events::UnavailableOutcome::Deferred { defers: 1 }
    ));
    assert!(matches!(
        terminals[1].outcome,
        crate::topology::events::UnavailableOutcome::Deferred { defers: 2 }
    ));
    assert!(matches!(
        terminals[2].outcome,
        crate::topology::events::UnavailableOutcome::Parked { .. }
    ));
    assert_eq!(
        interrupted_sequences(&fixture),
        vec![1],
        "only the planted stale verification was settled interrupted; none of the three \
         outages was mistaken for one"
    );
}

pub(super) fn run_a_gate_whose_runner_lost_it_after_start_and_reclaimed_it_defers_as_an_outage() {
    let fixture = Fixture::two_tasks("gate-gone");
    plant_stale_verification(&fixture);
    let driven = drive(
        &fixture,
        &DriveSeams {
            gate_fails: Some(crate::error::ProcessFate::Gone),
            ..DriveSeams::default()
        },
        1,
    );
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Unavailable { parked: false, .. }))
        ),
        "a process the Runner established gone is an observed outage: {:?}",
        driven.progress
    );
    let terminals = unavailable_terminals(&driven.log);
    let crate::topology::events::UnavailableCause::Infrastructure {
        kind: crate::topology::events::InfrastructureKind::Other { detail },
    } = &terminals[0].cause
    else {
        panic!(
            "not a spawn failure, an outage of its own: {:?}",
            terminals[0].cause
        );
    };
    assert!(
        detail.contains("gone") && detail.contains("gate"),
        "the terminal says the Runner lost a started gate: {detail}"
    );
    assert!(
        fixture.manager().intents().expect("intents").is_empty(),
        "with no process alive the snapshot and staging were reclaimed at the terminal"
    );
}

pub(super) fn run_an_unresolved_verification_leaves_its_entitlements_with_the_open_transaction() {
    let fixture = Fixture::two_tasks("unresolved-entitlements");
    plant_stale_verification(&fixture);
    let fake = runtime_holding_the_record();
    for op in RUNTIME_LOST_MID_GATE {
        fake.set_unreachable(op);
    }
    let runner = production_container_runner(&fixture, &fake);
    let driven = drive_with(
        &fixture,
        &DriveSeams::default(),
        2,
        &runner,
        &mut HarnessTopologyHooks::new(harness()),
    );
    assert!(
        driven.progress.first().is_some_and(Result::is_err),
        "the first step ends the command resumably: {:?}",
        driven.progress
    );
    assert_eq!(fake.container_names().len(), 1, "the running gate survives");
    assert!(
        unavailable_terminals(&driven.log).is_empty(),
        "no terminal was appended over the running gate"
    );
    assert!(
        driven.transaction_open,
        "the verification transaction is still open in the fold"
    );
    assert_eq!(
        driven.pipeline_held, 1,
        "the open transaction is what holds the pipeline entitlement now"
    );
    assert_eq!(
        (driven.entitlements_held, driven.reservations_cancelled),
        (0, 0),
        "the provisional reservation converted at merge_verification_started, before any \
         process ran, exactly as C.side_effect_vs_event_ordering has it, and nothing cancelled \
         it; it is not what holds the entitlements after the append, so a count of it says \
         nothing about a release"
    );
    assert_eq!(
        driven.log.len(),
        TopologyFold::parse_log(&fixture.log_bytes())
            .expect("the log parses")
            .len(),
        "the second step in the same incarnation appended nothing"
    );
    assert!(
        !matches!(
            driven.progress.get(1),
            Some(Ok(Progress::Integrated { .. }
                | Progress::Rejected { .. }
                | Progress::Unavailable { .. }))
        ),
        "the second step admitted no sequence beside the open transaction: {:?}",
        driven.progress
    );
    assert_eq!(
        fake.container_names().len(),
        1,
        "and started no second gate beside the surviving one"
    );
    assert_eq!(
        last_event_kind(&fixture),
        "merge_verification_started",
        "the transaction is the next resume's to settle"
    );
}

pub(super) fn run_a_git_error_observed_by_the_verification_settles_an_infrastructure_outage() {
    let fixture = Fixture::two_tasks("git-state");
    plant_stale_verification(&fixture);
    let driven = drive(
        &fixture,
        &DriveSeams {
            input_git_error: true,
            ..DriveSeams::default()
        },
        1,
    );
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Unavailable { parked: false, .. }))
        ),
        "foreign Git state under the review-input reader is an outage of the sequence, \
         not an interruption: {:?}",
        driven.progress
    );
    let terminals = unavailable_terminals(&driven.log);
    let crate::topology::events::UnavailableCause::Infrastructure {
        kind: crate::topology::events::InfrastructureKind::Other { detail },
    } = &terminals[0].cause
    else {
        panic!(
            "an infrastructure outage of its own kind: {:?}",
            terminals[0].cause
        );
    };
    assert!(
        detail.contains("foreign Git state") && detail.contains("index"),
        "the terminal carries what Git reported: {detail}"
    );
    assert!(
        matches!(
            terminals[0].outcome,
            crate::topology::events::UnavailableOutcome::Deferred { defers: 1 }
        ),
        "deferred inside the allowance: {:?}",
        terminals[0].outcome
    );
    assert!(
        driven.reviewer_models.is_empty(),
        "no reviewer ran on a tree the verification could not read"
    );
    assert!(
        fixture.manager().intents().expect("intents").is_empty(),
        "the staging worktree with the corrupt index was reclaimed with force at the terminal"
    );
}

pub(super) fn run_a_gate_that_times_out_during_integration_verification_defers_instead_of_registering_a_repair()
 {
    let fixture = Fixture::two_tasks("gate-timeout");
    plant_stale_verification(&fixture);
    let driven = drive(
        &fixture,
        &DriveSeams {
            gate_times_out: true,
            ..DriveSeams::default()
        },
        1,
    );
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Unavailable { parked: false, .. }))
        ),
        "a timeout is not a repair (decisions.repairs.not_repairs): {:?}",
        driven.progress
    );
    assert!(
        driven
            .log
            .iter()
            .all(|event| !matches!(event.body, TopologyEventBody::MergeRejected { .. })),
        "no repair was registered for a gate that produced no verdict"
    );
    let terminals = unavailable_terminals(&driven.log);
    let crate::topology::events::UnavailableCause::Infrastructure {
        kind: crate::topology::events::InfrastructureKind::Other { detail },
    } = &terminals[0].cause
    else {
        panic!("an outage of its own kind: {:?}", terminals[0].cause);
    };
    assert!(
        detail.contains("timed out") && detail.contains("gate"),
        "the terminal names the timed-out gate: {detail}"
    );
    assert!(
        driven.reviewer_models.is_empty(),
        "no reviewer ran after a gate that produced no verdict"
    );
}

pub(super) fn run_a_reviewer_whose_process_never_started_is_a_runner_spawn_failure() {
    use crate::error::ProcessFate;
    use crate::topology::events::{InfrastructureKind, UnavailableCause, UnavailableOutcome};

    let cause = |tag: &str, fate: ProcessFate| {
        let fixture = Fixture::build(
            tag,
            Damage {
                two_tasks: true,
                ..Damage::default()
            },
        );
        plant_stale_verification(&fixture);
        let driven = drive(
            &fixture,
            &DriveSeams {
                review_fails: Some(fate),
                ..DriveSeams::default()
            },
            1,
        );
        let terminals = unavailable_terminals(&driven.log);
        assert_eq!(
            terminals.len(),
            1,
            "the reviewer's runner failure settles exactly one terminal: {terminals:?}"
        );
        let terminal = terminals
            .first()
            .expect("the terminal just counted")
            .clone();
        assert!(
            matches!(terminal.outcome, UnavailableOutcome::Deferred { .. }),
            "containment and deferral are unchanged by the attribution: {:?}",
            terminal.outcome
        );
        terminal.cause
    };

    assert_eq!(
        cause("reviewer-never-started", ProcessFate::NeverStarted),
        UnavailableCause::Infrastructure {
            kind: InfrastructureKind::RunnerSpawnFailure
        },
        "a reviewer's process that was never started is the runner's failure, not the \
         reviewer's answer"
    );
    assert_eq!(
        cause("reviewer-gone", ProcessFate::Gone),
        UnavailableCause::Infrastructure {
            kind: InfrastructureKind::ReviewUnavailable
        },
        "and a reviewer whose process started and is now gone is still an unavailable review: \
         INV-23 names the never-started fate and no other"
    );
}
