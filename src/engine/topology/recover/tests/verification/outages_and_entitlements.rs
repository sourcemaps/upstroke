#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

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
