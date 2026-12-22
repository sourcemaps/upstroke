#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_a_paid_review_that_parks_is_charged_live_and_its_cost_replays() {
    let options =
        crate::engine::coordinator::topology_question_options(crate::ir::QuestionKind::Clarify);
    let fixture = Fixture::two_tasks("paid-park");
    plant_stale_verification(&fixture);
    let driven = drive(
        &fixture,
        &DriveSeams {
            review_needs_human: true,
            review_cost_usd: Some(2.5),
            run_ceiling_usd: Some(2.2),
            answer: Some(crate::ir::Answer::Answered {
                text: options[0].clone(),
            }),
            ..DriveSeams::default()
        },
        3,
    );
    let shapes: Vec<String> = driven
        .progress
        .iter()
        .map(|step| match step {
            Ok(Progress::Unavailable { parked, .. }) => format!("unavailable(parked={parked})"),
            Ok(Progress::Answered { declined, .. }) => format!("answered(declined={declined})"),
            Ok(Progress::BudgetExceeded) => "budget_exceeded".to_owned(),
            other => format!("{other:?}"),
        })
        .collect();
    assert_eq!(
        shapes,
        vec![
            "unavailable(parked=true)",
            "answered(declined=false)",
            "budget_exceeded"
        ],
        "the paid review parks, the answer returns the candidate, and the live total refuses \
         the next integration under the ceiling"
    );
    assert!(
        (driven.spend_after - (driven.spend_before + 2.5)).abs() < 1e-9,
        "the parked review was charged live: {} -> {}",
        driven.spend_before,
        driven.spend_after
    );
    assert!(
        driven.spend_before < 2.2 && driven.spend_after > 2.2,
        "the ceiling sits between the replayed and the live total: {} < 2.2 < {}",
        driven.spend_before,
        driven.spend_after
    );

    assert_eq!(
        unavailable_terminals(&driven.log)
            .iter()
            .map(|terminal| terminal
                .reviews
                .iter()
                .map(|review| review.cost_usd)
                .collect::<Vec<_>>())
            .collect::<Vec<_>>(),
        vec![vec![Some(2.5)]],
        "the parked terminal carries the review pass its verification charged"
    );
    let replayed = crate::engine::topology::select::Spend::replay(&driven.log).run_total();
    assert!(
        (replayed - driven.spend_after).abs() < 1e-9,
        "PR8-R2-SPEND-REPLAY: a replay restores {replayed} where the incarnation that parked the \
         candidate reached {}; `merge_verification_unavailable` now carries the review records \
         the verification charged, so replay and the live charge agree",
        driven.spend_after
    );
}

/// PR8-R2-SPEND-REPLAY's own sequence, across the restart that is the whole of
/// it: the paid park charges the run live, the answer returns the candidate,
/// and a second incarnation replaying that log must refuse the integration the
/// first one refused. Before the terminal carried its reviews the replayed
/// total came back without the 2.50 and the restarted selector admitted it.
pub(in super::super) fn run_the_cost_of_a_parked_verification_still_refuses_the_next_integration_after_a_restart()
 {
    let options =
        crate::engine::coordinator::topology_question_options(crate::ir::QuestionKind::Clarify);
    let fixture = Fixture::two_tasks("paid-park-restart");
    plant_stale_verification(&fixture);
    let paid = DriveSeams {
        review_needs_human: true,
        review_cost_usd: Some(2.5),
        run_ceiling_usd: Some(2.2),
        answer: Some(crate::ir::Answer::Answered {
            text: options[0].clone(),
        }),
        ..DriveSeams::default()
    };
    let first = drive_as(
        &fixture,
        "resumer-park",
        &runtime_holding_the_record(),
        &paid,
        2,
        &driven_runner(&paid),
        &mut HarnessTopologyHooks::new(harness()),
    );
    let shapes: Vec<String> = first
        .progress
        .iter()
        .map(|step| match step {
            Ok(Progress::Unavailable { parked, .. }) => format!("unavailable(parked={parked})"),
            Ok(Progress::Answered { declined, .. }) => format!("answered(declined={declined})"),
            other => format!("{other:?}"),
        })
        .collect();
    assert_eq!(
        shapes,
        vec!["unavailable(parked=true)", "answered(declined=false)"],
        "the paid review parks and the answer returns the candidate to the queue"
    );
    assert!(
        first.spend_before < 2.2 && first.spend_after > 2.2,
        "the ceiling sits between the first incarnation's opening and closing total: {} < 2.2 < {}",
        first.spend_before,
        first.spend_after
    );

    let restarted = DriveSeams {
        run_ceiling_usd: Some(2.2),
        ..DriveSeams::default()
    };
    let second = drive_as(
        &fixture,
        "resumer-restart",
        &runtime_holding_the_record(),
        &restarted,
        1,
        &driven_runner(&restarted),
        &mut HarnessTopologyHooks::new(harness()),
    );
    assert!(
        matches!(second.progress.first(), Some(Ok(Progress::BudgetExceeded))),
        "the restarted incarnation refuses the integration the one before it refused: {:?}",
        second.progress
    );
    assert!(
        second.reviewer_models.is_empty(),
        "so no reviewer was invoked by it: {:?}",
        second.reviewer_models
    );
    assert!(
        (second.spend_before - first.spend_after).abs() < 1e-9,
        "and its replayed total is the one the parked incarnation reached: {} vs {}",
        second.spend_before,
        first.spend_after
    );
}

pub(super) fn run_an_integration_reviews_cost_reaches_the_run_spend() {
    let fixture = Fixture::two_tasks("integration-spend");
    plant_stale_verification(&fixture);
    let driven = drive(
        &fixture,
        &DriveSeams {
            review_cost_usd: Some(2.5),
            ..DriveSeams::default()
        },
        1,
    );
    driven
        .progress
        .first()
        .expect("one step")
        .as_ref()
        .expect("the re-verification publishes");
    assert!(
        (driven.spend_after - (driven.spend_before + 2.5)).abs() < 1e-9,
        "the integration review charged 2.5 and spend went {} -> {}",
        driven.spend_before,
        driven.spend_after
    );
    let replayed = crate::engine::topology::select::Spend::replay(&driven.log).run_total();
    assert!(
        (replayed - driven.spend_after).abs() < 1e-9,
        "a replay of the log charges what the live run charged: {replayed} vs {}",
        driven.spend_after
    );
}

pub(super) fn run_a_verification_park_answer_is_ingested_and_the_candidate_re_verifies() {
    let options =
        crate::engine::coordinator::topology_question_options(crate::ir::QuestionKind::Clarify);
    let fixture = Fixture::two_tasks("park-answered");
    plant_stale_verification(&fixture);
    append_events(
        &fixture,
        &[TopologyEventBody::MergeVerificationUnavailable {
            data: crate::topology::events::MergeVerificationUnavailable {
                sequence: crate::topology::events::SequenceId(1),
                cause: crate::topology::events::UnavailableCause::HumanRequired {
                    verdict: "a person must decide this integration".to_owned(),
                },
                outcome: crate::topology::events::UnavailableOutcome::Parked {
                    question: crate::topology::events::FrozenQuestion {
                        id: crate::ir::QuestionId("q-park-planted".to_owned()),
                        key: ALPHA,
                        kind: crate::ir::QuestionKind::Clarify,
                        context: "integration verification needs a person".to_owned(),
                        options: options.clone(),
                    },
                },
                reviews: Vec::new(),
            },
        }],
    );
    let driven = drive(
        &fixture,
        &DriveSeams {
            answer: Some(crate::ir::Answer::Answered {
                text: options[0].clone(),
            }),
            ..DriveSeams::default()
        },
        2,
    );
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Answered {
                key: ALPHA,
                declined: false,
                ..
            }))
        ),
        "the verification-park answer was ingested: {:?}",
        driven.progress
    );
    assert!(
        matches!(
            driven.progress.get(1),
            Some(Ok(Progress::Integrated {
                key: ALPHA,
                sequence: crate::topology::events::SequenceId(2),
                ..
            }))
        ),
        "an answered park returns the candidate to the queue and it re-verifies: {:?}",
        driven.progress
    );
}

struct BlockNthSnapshotAdd {
    rest: HarnessTopologyHooks,
    blocked: PathBuf,
    at: usize,
    adds: usize,
}

impl crate::workspace_manager::EffectHooks for BlockNthSnapshotAdd {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        if site == EffectSiteId::Snapshot(crate::topology::effects::SnapshotSite::Add)
            && phase == HookPhase::Before
        {
            self.adds += 1;
            if self.adds == self.at {
                crate::workspace_manager::fixture::write_file(
                    &self.blocked.join("occupied"),
                    b"a foreign non-empty directory",
                );
            }
        }
        Injection::Proceed
    }

    fn refusal_cause(&self) -> Option<String> {
        None
    }
}

impl TopologyHooks for BlockNthSnapshotAdd {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        self
    }

    fn rundir(&mut self) -> &mut dyn crate::rundir::RunDirHooks {
        self.rest.rundir()
    }

    fn events(&mut self) -> &mut dyn crate::events::log::EventHooks {
        self.rest.events()
    }

    fn container(&mut self) -> &mut dyn crate::runner::container::ContainerHooks {
        self.rest.container()
    }

    fn spawn(&mut self) -> &mut dyn crate::agent::proc::SpawnHooks {
        self.rest.spawn()
    }
}

pub(super) fn run_a_completed_integration_review_is_charged_when_the_next_reviewers_snapshot_fails()
{
    let fixture = Fixture::build(
        "paid-review-then-failed-snapshot",
        Damage {
            two_tasks: true,
            integration_second_opinion: true,
            ..Damage::default()
        },
    );
    plant_stale_verification(&fixture);
    let blocked = fixture
        .manager()
        .slot_path(&crate::workspace_manager::Slot::Snapshot {
            name: crate::workspace_manager::SnapshotName::integration_review(2, 1),
        });
    let mut hooks = BlockNthSnapshotAdd {
        rest: HarnessTopologyHooks::new(harness()),
        blocked,
        at: 3,
        adds: 0,
    };
    let driven = drive_hooked(
        &fixture,
        &DriveSeams {
            review_cost_usd: Some(2.5),
            run_ceiling_usd: Some(2.2),
            ..DriveSeams::default()
        },
        3,
        &mut hooks,
    );

    let unavailable = unavailable_terminals(&driven.log);
    assert_eq!(
        unavailable.len(),
        1,
        "the failed snapshot settles one unavailable terminal: {unavailable:?}"
    );
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(crate::engine::topology::run::Progress::Unavailable {
                parked: false,
                ..
            }))
        ),
        "the second snapshot's Git error is an infrastructure deferral, not a park and not the \
         end of the command: {:?}",
        driven.progress
    );
    assert!(
        (driven.spend_after - driven.spend_before - 2.5).abs() < 1e-9,
        "the review that returned is charged live even though the judgement it belonged to \
         failed afterwards: {} -> {}",
        driven.spend_before,
        driven.spend_after
    );
    assert!(
        driven.spend_before < 2.2 && driven.spend_after > 2.2,
        "the ceiling sits between the replayed and the live total: {} < 2.2 < {}",
        driven.spend_before,
        driven.spend_after
    );
    assert_eq!(
        driven.reviewer_models.len(),
        1,
        "one review crossed the ceiling, so this incarnation admits no further review: {:?}",
        driven.reviewer_models
    );
    assert_eq!(
        unavailable
            .iter()
            .map(|terminal| terminal
                .reviews
                .iter()
                .map(|review| review.cost_usd)
                .collect::<Vec<_>>())
            .collect::<Vec<_>>(),
        vec![vec![Some(2.5)]],
        "the deferred terminal carries the pass that returned, which is the whole of the spend \
         this verification made: {unavailable:?}"
    );
    let replayed = crate::engine::topology::select::Spend::replay(&driven.log).run_total();
    assert!(
        (replayed - driven.spend_after).abs() < 1e-9,
        "and a replay charges it again, so a restart is refused where this incarnation was: \
         {replayed} vs {}",
        driven.spend_after
    );
}
