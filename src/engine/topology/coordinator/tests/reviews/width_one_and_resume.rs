#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

fn failing_the_snapshot_after(wide: &Wide, passing: u32) -> CasFailing {
    let mut hooks = CasFailing::over(wide);
    hooks.effects.fail_at = Some((snapshot_add(), passing));
    hooks
}

pub(super) fn a_verifications_own_error_after_two_paid_passes_is_recorded_before_the_step_ends_at_width_one()
 {
    let mut wide = stale_at_width_one("coordinator-o14-r1", 3, unlimited());
    let mut hooks = failing_the_snapshot_after(&wide, 3);
    let seams = wide.env.seams();
    let error = wide
        .run
        .step(&seams, &mut hooks)
        .expect_err("the third reviewer's snapshot add fails");
    assert!(
        error.to_string().contains("was made to fail"),
        "the verification's own error ends the step: {error}"
    );
    let events = wide.env.durable_events();
    let sequence = SequenceId(2);
    assert_eq!(
        kinds_of(&events).last(),
        Some(&"merge_verification_charged"),
        "the record is the step's last append: {:?}",
        kinds_of(&events)
    );
    records_both_passes(&wide, sequence);
    assert!(
        verifying(wide.run.fold(), sequence),
        "the fold still holds sequence 2 open: {:?}",
        wide.run.fold().transaction()
    );
}

pub(super) fn a_restart_after_two_recorded_passes_still_refuses_the_ceiling() {
    let mut wide = stale_at_width_one("coordinator-o14-r2", 3, unlimited());
    let before = wide.run.spend().run_usd();
    let mut hooks = failing_the_snapshot_after(&wide, 3);
    let seams = wide.env.seams();
    wide.run
        .step(&seams, &mut hooks)
        .expect_err("the third reviewer's snapshot add fails");
    drop(hooks);
    let live = wide.run.spend().run_usd();
    assert!(
        (live - before - 2.0 * PASS_COST).abs() < 1e-9,
        "the step charged two passes live: {before} -> {live}"
    );
    records_both_passes(&wide, SequenceId(2));
    let limit = before + 1.5 * PASS_COST;
    let (_, mut resumed) = wide
        .resume(
            "inc-3",
            answering_two(),
            crate::engine::topology::select::Ceiling {
                run_usd: Some(limit),
                task_usd: None,
            },
        )
        .expect("the next process resumes");
    let events = resumed.env.durable_events();
    let kinds = kinds_of(&events);
    assert_eq!(
        terminals_of(&events, SequenceId(2)),
        vec!["merge_verification_interrupted"],
        "recovery settles sequence 2 interrupted: {kinds:?}"
    );
    assert!(
        position(&kinds, "merge_verification_charged", 0)
            < position(&kinds, "merge_verification_interrupted", 1),
        "recovery's interrupted terminal follows the record: {kinds:?}"
    );
    let mut hooks = resumed.env.hooks();
    let seams = resumed.env.seams();
    let progress = resumed
        .run
        .step(&seams, &mut hooks)
        .expect("the first step of the restart");
    assert!(
        matches!(progress, Progress::BudgetExceeded),
        "the restart is refused where the incarnation before it was: {progress:?} (limit \
         {limit}, replayed {})",
        resumed.run.spend().run_usd()
    );
    assert!(
        !resumed
            .env
            .runner
            .ran()
            .iter()
            .any(|ran| review_pass(&ran.invocation, 0)),
        "no reviewer runs in the restart"
    );
}

pub(super) fn an_unresolved_reviewer_after_two_paid_passes_is_recorded_and_its_transaction_stays_open_at_width_one()
 {
    let mut wide = stale_at_width_one("coordinator-o14-r3", 3, unlimited());
    let sequence = SequenceId(2);
    wide.env
        .runner
        .ending_unresolved(SequenceIdentities::new(sequence).review_pass(2, 0));
    let mut hooks = wide.env.hooks();
    let seams = wide.env.seams();
    let error = wide
        .run
        .step(&seams, &mut hooks)
        .expect_err("the third reviewer's process ends unresolved");
    assert!(
        error.to_string().contains("could not establish"),
        "the unresolved reviewer's error ends the step: {error}"
    );
    let events = wide.env.durable_events();
    assert_eq!(
        kinds_of(&events).last(),
        Some(&"merge_verification_charged"),
        "{:?}",
        kinds_of(&events)
    );
    records_both_passes(&wide, sequence);
    assert!(
        terminals_of(&events, sequence).is_empty(),
        "no terminal settles the verification while its process may run: {:?}",
        kinds_of(&events)
    );
    assert!(verifying(wide.run.fold(), sequence));
    assert_eq!(
        crate::engine::topology::select::Entitlements::of(wide.run.fold()).merge_held(),
        1,
        "the open transaction still holds its entitlement"
    );
    let replayed = crate::engine::topology::select::Spend::replay(&events);
    let (_, resumed) = wide
        .resume("inc-3", answering_two(), unlimited())
        .expect("the next process resumes");
    let events = resumed.env.durable_events();
    assert_eq!(
        terminals_of(&events, sequence),
        vec!["merge_verification_interrupted"],
        "the census and recovery settle it interrupted: {:?}",
        kinds_of(&events)
    );
    let again = crate::engine::topology::select::Spend::replay(&events);
    let key = started_key(&events, sequence);
    assert!(
        (again.run_usd() - replayed.run_usd()).abs() < 1e-9
            && (again.task_usd(key) - replayed.task_usd(key)).abs() < 1e-9,
        "the interrupted terminal adds no cost and the record is counted once: {} -> {}",
        replayed.run_usd(),
        again.run_usd()
    );
    records_both_passes(&resumed, sequence);
}

pub(super) fn a_second_recording_of_a_sequence_is_refused_before_its_line_and_warned() {
    let mut wide = stale_at_width_one("coordinator-o14-r19", 3, unlimited());
    let mut hooks = failing_the_snapshot_after(&wide, 3);
    let seams = wide.env.seams();
    wide.run
        .step(&seams, &mut hooks)
        .expect_err("the third reviewer's snapshot add fails");
    let sequence = SequenceId(2);
    let (_, reviews) = charged_records(&wide.env.durable_events())
        .into_iter()
        .next()
        .expect("the record");
    let lines = wide.env.durable_events().len();
    wide.run
        .record_charged(
            crate::engine::topology::run::Charged { sequence, reviews },
            &seams,
            &mut hooks,
        )
        .expect("a refused second offer is a warning, not an error");
    assert_eq!(
        wide.env.durable_events().len(),
        lines,
        "nothing was appended for the second offer"
    );
    assert!(
        wide.run
            .warnings()
            .iter()
            .any(|warning| warning.contains(DUPLICATE_OFFER)),
        "the refused second offer is warned of: {:?}",
        wide.run.warnings()
    );
    two_passes_recorded(&wide, sequence);
}

pub(super) fn a_verification_that_fails_before_any_charge_records_nothing() {
    let mut wide = stale_at_width_one("coordinator-o14-c1", 3, unlimited());
    let mut hooks = failing_the_snapshot_after(&wide, 1);
    let seams = wide.env.seams();
    wide.run
        .step(&seams, &mut hooks)
        .expect_err("the first reviewer's snapshot add fails");
    let events = wide.env.durable_events();
    assert_eq!(
        kinds_of(&events).last(),
        Some(&"merge_verification_started"),
        "nothing is appended for a verification that charged nothing: {:?}",
        kinds_of(&events)
    );
    assert!(charged_records(&events).is_empty());
    let replayed = crate::engine::topology::select::Spend::replay(&events);
    assert!((replayed.run_usd() - wide.run.spend().run_usd()).abs() < 1e-9);
}

pub(super) fn a_resume_after_a_charged_record_settles_the_verification_interrupted_and_counts_its_passes_once()
 {
    let mut wide = stale_at_width_one("coordinator-o14-resume", 3, unlimited());
    let mut hooks = failing_the_snapshot_after(&wide, 3);
    let seams = wide.env.seams();
    wide.run
        .step(&seams, &mut hooks)
        .expect_err("the third reviewer's snapshot add fails");
    drop(hooks);
    let sequence = SequenceId(2);
    let (_, reviews) = charged_records(&wide.env.durable_events())
        .into_iter()
        .next()
        .expect("the record is durable");
    let run_id = wide.run.fold().started().expect("started").run_id.clone();
    let (_, mut resumed) = wide
        .resume("inc-3", answering_two(), unlimited())
        .expect("the next process resumes");
    let events = resumed.env.durable_events();
    let kinds = kinds_of(&events);
    assert_eq!(
        terminals_of(&events, sequence),
        vec!["merge_verification_interrupted"],
        "{kinds:?}"
    );
    let manager = resumed.env.fixture.manager.clone();
    let intents = manager.intents().expect("the intents are listable");
    assert!(
        !intents.contains(&crate::engine::topology::integrate::staging_slot(sequence))
            && !snapshot_names(&intents)
                .iter()
                .any(|name| name.starts_with("s2-")),
        "the staging and the snapshots of sequence 2 are reclaimed: {intents:?}"
    );
    assert_eq!(
        manager
            .direct_ref_target(
                crate::engine::topology::integrate::prepared_pin_ref(&run_id, sequence).as_str()
            )
            .expect("the pin is readable"),
        None,
        "the pin is deleted"
    );
    let second = resumed
        .run
        .fold()
        .plan_transition(&charged_event(sequence, &reviews))
        .expect_err("a second record for the sequence is refused after the resume");
    assert!(
        second
            .to_string()
            .contains("already records the review passes"),
        "the resumed fold still knows the sequence's record: {second}"
    );
    let carrying = TopologyEvent {
        ts: "2026-10-08T00:00:00.000Z".to_owned(),
        body: TopologyEventBody::MergeVerificationUnavailable {
            data: crate::topology::events::MergeVerificationUnavailable {
                sequence,
                cause: crate::topology::events::UnavailableCause::Infrastructure {
                    kind: crate::topology::events::InfrastructureKind::ReviewerTimeout,
                },
                outcome: crate::topology::events::UnavailableOutcome::Deferred { defers: 1 },
                reviews,
            },
        },
    };
    assert!(
        resumed.run.fold().plan_transition(&carrying).is_err(),
        "a carrying terminal for the sequence is refused after the resume"
    );
    let mut hooks = resumed.env.hooks();
    let seams = resumed.env.seams();
    let progress = resumed
        .run
        .step(&seams, &mut hooks)
        .expect("the candidate verifies again");
    assert!(
        matches!(progress, Progress::Integrated { sequence: again, .. } if again == SequenceId(3)),
        "the candidate re-verifies under the next sequence: {progress:?}"
    );
    drop(hooks);
    records_both_passes(&resumed, sequence);
}

pub(super) fn refusals_across_resumes_each_record_their_passes_and_the_ceiling_stops_the_run() {
    let mut wide = stale_at_width_one("coordinator-o14-refusals", 3, unlimited());
    let start = wide.run.spend().run_usd();
    let limit = start + 4.0 * PASS_COST;
    let ceiling = crate::engine::topology::select::Ceiling {
        run_usd: Some(limit),
        task_usd: None,
    };
    for incarnation in ["inc-3", "inc-4"] {
        let mut hooks = failing_the_snapshot_after(&wide, 3);
        let seams = wide.env.seams();
        wide.run
            .step(&seams, &mut hooks)
            .expect_err("the persistent fault refuses the verification again");
        drop(hooks);
        wide = wide
            .resume(incarnation, answering_two(), ceiling)
            .expect("the next process resumes")
            .1;
    }
    let events = wide.env.durable_events();
    let records: Vec<(u32, usize)> = charged_records(&events)
        .iter()
        .map(|(sequence, reviews)| (sequence.0, reviews.len()))
        .collect();
    assert_eq!(
        records,
        vec![(2, 2), (3, 2)],
        "one record of two passes per refused sequence: {:?}",
        kinds_of(&events)
    );
    let replayed = crate::engine::topology::select::Spend::replay(&events);
    let without = crate::engine::topology::select::Spend::replay(&unrecorded(&events));
    assert!(
        (replayed.run_usd() - without.run_usd() - 4.0 * PASS_COST).abs() < 1e-9,
        "each sequence's passes are counted once: {} -> {}",
        without.run_usd(),
        replayed.run_usd()
    );
    let mut hooks = wide.env.hooks();
    let seams = wide.env.seams();
    let progress = wide.run.step(&seams, &mut hooks).expect("the next step");
    assert!(
        matches!(progress, Progress::BudgetExceeded),
        "the ceiling stops the run: {progress:?}"
    );
}
