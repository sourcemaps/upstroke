#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

fn pipelines_failing_the_snapshot_after(
    wide: &Wide,
    passing: u32,
    arm: Option<(
        crate::topology::effects::SubEffectPoint,
        crate::topology::effects::InjectionMode,
    )>,
) -> PipelineSeams {
    let mut pipelines = wide.env.pipelines();
    let harness = std::sync::Arc::clone(&wide.env.harness);
    pipelines.hooks = std::sync::Arc::new(move || {
        Box::new(ArmingOnTheFault {
            inner: crate::engine::topology::seams::HarnessTopologyHooks::new(
                std::sync::Arc::clone(&harness),
            ),
            effects: FailingOnce {
                effects: crate::workspace_manager::HarnessEffects::new(std::sync::Arc::clone(
                    &harness,
                )),
                fail_at: Some((snapshot_add(), passing)),
            },
            harness: std::sync::Arc::clone(&harness),
            arm,
            abort_at_the_next_append: false,
        }) as Box<dyn TopologyHooks + Send>
    });
    pipelines
}

pub(super) fn an_unresolved_reviewer_after_two_paid_passes_is_recorded_at_width_three() {
    let tasks = two();
    let mut wide = Wide::started_with(
        "coordinator-o14-r4",
        &tasks,
        3,
        reviewing(3),
        holding(&tasks, &[]),
    );
    let sequence = SequenceId(1);
    let third = SequenceIdentities::new(sequence).review_pass(2, 0);
    wide.env.runner.ending_unresolved(third.clone());
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut scheduler = alpha_then_beta(&runner);
    let error =
        drive(&mut wide, Some(&mut scheduler)).expect_err("the unresolved end fails the command");
    drop(scheduler);
    assert!(
        error.to_string().contains("unresolved"),
        "the unresolved end ends the command: {error}"
    );
    records_both_passes(&wide, sequence);
    let events = wide.env.durable_events();
    assert!(
        terminals_of(&events, sequence).is_empty(),
        "{:?}",
        kinds_of(&events)
    );
    settled_but(&mut wide.run, std::slice::from_ref(&third)).unwrap_or_else(|ledger| {
        panic!("the unresolved reviewer keeps its registration: {ledger}")
    });
    replay_equals_live(&wide);
}

pub(super) fn a_verifications_own_error_after_two_paid_passes_at_width_three_is_recorded_before_the_command_ends()
 {
    let tasks = two();
    let mut wide = Wide::started_with(
        "coordinator-o14-r8",
        &tasks,
        3,
        reviewing(3),
        holding(&tasks, &[]),
    );
    let pipelines = pipelines_failing_the_snapshot_after(&wide, 3, None);
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut scheduler = alpha_then_beta(&runner);
    let mut hooks = wide.env.hooks();
    let error = wide
        .run
        .run_concurrently(
            &wide.env.seams(),
            &pipelines,
            &mut hooks,
            Some(&mut scheduler),
        )
        .expect_err("the third reviewer's snapshot add fails");
    drop(scheduler);
    assert!(
        error.to_string().contains("was made to fail"),
        "the verification's own error ends the command: {error}"
    );
    let events = wide.env.durable_events();
    assert_eq!(
        kinds_of(&events).last(),
        Some(&"merge_verification_charged"),
        "the record is the command's last append: {:?}",
        kinds_of(&events)
    );
    records_both_passes(&wide, SequenceId(1));
    replay_equals_live(&wide);
}

pub(super) fn the_charged_records_append_error_replaces_the_verifications_error_as_the_commands_outcome()
 {
    use crate::topology::effects::{InjectionMode, SubEffectPoint};
    for (shape, point, present) in [
        ("partial-write", SubEffectPoint::Written, false),
        ("sync", SubEffectPoint::Synced, true),
    ] {
        let tasks = two();
        let mut wide = Wide::durable(
            &format!("coordinator-o14-r20-{shape}"),
            &tasks,
            3,
            reviewing(3),
            holding(&tasks, &[]),
        );
        let pipelines = pipelines_failing_the_snapshot_after(
            &wide,
            3,
            Some((point, InjectionMode::ErrorReturn)),
        );
        let runner = std::sync::Arc::clone(&wide.env.runner);
        let mut scheduler = alpha_then_beta(&runner);
        let mut hooks = wide.env.hooks();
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
            "{shape}: the command's error is the record's append error: {message}"
        );
        assert!(
            wide.run.warnings().iter().any(|warning| warning
                .contains("ends the command in place of what had ended the verification")
                && warning.contains("was made to fail")),
            "{shape}: a warning keeps the verification's own error: {:?}",
            wide.run.warnings()
        );
        assert!(wide.run.fold().is_poisoned(), "{shape}");
        let durable = kinds_of_log(&wide);
        assert_eq!(
            durable.last(),
            Some(if present {
                &"merge_verification_charged"
            } else {
                &"merge_verification_started"
            }),
            "{shape}: nothing follows the failed line: {durable:?}"
        );
        let (_, resumed) = wide
            .resume("inc-2", answering_two(), unlimited())
            .unwrap_or_else(|error| panic!("{shape}: the next process resumes: {error}"));
        let events = resumed.env.durable_events();
        assert_eq!(
            terminals_of(&events, SequenceId(1)),
            vec!["merge_verification_interrupted"],
            "{shape}: {:?}",
            kinds_of(&events)
        );
        if present {
            records_both_passes(&resumed, SequenceId(1));
        } else {
            assert!(
                charged_records(&events).is_empty(),
                "{shape}: the record's line did not survive, so its passes are unknown spend"
            );
        }
    }
}

pub(super) fn a_publication_failure_after_merge_prepared_records_nothing() {
    let tasks = two();
    let mut wide = Wide::started_with(
        "coordinator-o14-c2",
        &tasks,
        3,
        reviewing(2),
        holding(&tasks, &[]),
    );
    let mut hooks = CasFailing::over(&wide);
    hooks.fail_after(
        crate::topology::effects::RefSite::CompareAndSwapIntegration,
        1,
    );
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut scheduler = alpha_then_beta(&runner);
    let pipelines = wide.env.pipelines();
    let error = wide
        .run
        .run_concurrently(
            &wide.env.seams(),
            &pipelines,
            &mut hooks,
            Some(&mut scheduler),
        )
        .expect_err("beta's verified publication fails its CAS");
    drop(scheduler);
    assert!(
        error.to_string().contains("CompareAndSwapIntegration"),
        "{error}"
    );
    let events = wide.env.durable_events();
    assert_eq!(
        kinds_of(&events).last(),
        Some(&"merge_prepared"),
        "nothing follows the terminal that carried the passes: {:?}",
        kinds_of(&events)
    );
    assert!(charged_records(&events).is_empty());
    assert!(
        !wide
            .run
            .warnings()
            .iter()
            .any(|warning| warning.contains("merge_verification_charged")),
        "the fold's refusal of a record a terminal made redundant warns of nothing: {:?}",
        wide.run.warnings()
    );
}

fn killed_at_the_record(shape: &str) {
    let handoff =
        crate::engine::topology::scaffold::kill_dir(&format!("coordinator-o14-kill-{shape}"));
    let temporary = crate::engine::topology::scaffold::kill_dir(RECORD_KILL_TEMPORARY);
    let mut environment = vec![
        ("UPSTROKE_TEST_KILL_DIR", handoff.path().as_os_str()),
        ("UPSTROKE_TEST_KILL_SHAPE", std::ffi::OsStr::new(shape)),
    ];
    environment.extend(crate::engine::topology::scaffold::child_temporary_of(
        temporary.path(),
    ));
    let status = crate::workspace_manager::fixture::run_kill_child_within(
        "engine::topology::coordinator::tests::charged_record_kill_child",
        &environment,
        crate::engine::topology::scaffold::KILL_CHILD_BOUND,
    )
    .unwrap_or_else(|| panic!("{shape}: the kill child did not end in time"));
    assert!(
        crate::workspace_manager::fixture::died_by_abort(&status),
        "{shape}: the child died at the record's append: {status:?}"
    );
    let root = std::fs::read_to_string(handoff.path().join(RECORD_HANDOFF))
        .unwrap_or_else(|error| panic!("{shape}: the child left no handoff: {error}"));
    let env = crate::engine::topology::scaffold::WideEnv::adopted(
        std::path::PathBuf::from(root),
        &two(),
        3,
        reviewing(3),
    );
    let started = env.durable_events();
    assert_eq!(
        kinds_of(&started).last(),
        Some(&"merge_verification_started"),
        "{shape}: the child died before its record's line was durable: {:?}",
        kinds_of(&started)
    );
    let bytes = std::fs::read(&env.log).expect("the child's log survives it");
    let tail = bytes
        .rsplit(|byte| *byte == b'\n')
        .next()
        .map(String::from_utf8_lossy)
        .unwrap_or_default();
    if shape == "torn" {
        assert!(
            tail.contains("merge_verification_charged"),
            "the child died part-way through writing its record: {tail:?}"
        );
    } else {
        assert!(
            tail.is_empty()
                && !String::from_utf8_lossy(&bytes).contains("merge_verification_charged"),
            "the child died before writing any of its record: {tail:?}"
        );
    }
    let (_, resumed) = env
        .resume("inc-3", answering_two(), unlimited())
        .unwrap_or_else(|error| panic!("{shape}: the next process resumes: {error}"));
    left_to_recovery_with_unknown_spend(&resumed, shape);
}

fn left_to_recovery_with_unknown_spend(resumed: &Wide, shape: &str) {
    let events = resumed.env.durable_events();
    let sequence = SequenceId(2);
    assert_eq!(
        terminals_of(&events, sequence),
        vec!["merge_verification_interrupted"],
        "{shape}: the census and step (f) settle the verification interrupted: {:?}",
        kinds_of(&events)
    );
    assert!(
        charged_records(&events).is_empty(),
        "{shape}: no record survived: {:?}",
        kinds_of(&events)
    );
    let opened = started_at(&events, sequence);
    let before = crate::engine::topology::select::Spend::replay(&events[..opened]);
    let after = crate::engine::topology::select::Spend::replay(&events);
    assert!(
        (after.run_usd() - before.run_usd()).abs() < 1e-9,
        "{shape}: the replayed total lacks both passes, which are unknown spend: {} -> {}",
        before.run_usd(),
        after.run_usd()
    );
}

pub(super) fn a_kill_before_the_charged_record_leaves_the_verification_to_recovery_with_unknown_spend()
 {
    killed_at_the_record("before");
}

pub(super) fn a_torn_charged_record_is_truncated_and_recovered_as_before_it() {
    killed_at_the_record("torn");
}

const GUEST_TEMPORARY: &str = r"C:\Users\Administrator\AppData\Local\Temp";

const GUEST_TEMPORARY_SLACK: usize = 12;

pub(super) fn the_record_kill_childs_deepest_git_dir_fits_the_windows_budget_under_the_guest_lanes_temporary_directory()
 {
    assert_eq!(GUEST_TEMPORARY.len(), 41, "{GUEST_TEMPORARY}");
    let temporary = crate::engine::topology::scaffold::kill_dir(RECORD_KILL_TEMPORARY);
    let fixture = crate::workspace_manager::fixture::Fixture::created(RECORD_KILL_TAG);
    let checkout = fixture
        .manager
        .slot_path(&crate::workspace_manager::Slot::Snapshot {
            name: crate::workspace_manager::SnapshotName::review(0, 0, 1, 0),
        });
    let nested = temporary
        .path()
        .file_name()
        .expect("the child's temporary directory is named");
    let root = fixture
        .root
        .file_name()
        .expect("the child's fixture root is named");
    let private = fixture
        .private
        .strip_prefix(&fixture.root)
        .expect("the private root is inside the fixture's root");
    let slot = checkout
        .strip_prefix(fixture.manager.private_root())
        .expect("the reviewer snapshot is inside the private root");
    let longer = format!("{GUEST_TEMPORARY}{}", "x".repeat(GUEST_TEMPORARY_SLACK));
    for temporary_directory in [GUEST_TEMPORARY, longer.as_str()] {
        let child = std::path::Path::new(temporary_directory)
            .join(nested)
            .join(root)
            .join(private)
            .join(slot);
        crate::workspace_manager::fixture::refuse_git_dir_over_the_windows_budget(&child)
            .unwrap_or_else(|refusal| panic!("under `{temporary_directory}`: {refusal}"));
    }
}

pub(super) fn an_append_error_on_the_charged_record_follows_the_surviving_prefix() {
    use crate::topology::effects::{InjectionMode, SubEffectPoint};
    for (shape, point, present) in [
        ("partial-write", SubEffectPoint::Written, false),
        ("sync", SubEffectPoint::Synced, true),
    ] {
        let mut wide =
            stale_at_width_one(&format!("coordinator-o14-append-{shape}"), 3, unlimited());
        let mut hooks = ArmingOnTheFault::over(&wide, 3, Some((point, InjectionMode::ErrorReturn)));
        let seams = wide.env.seams();
        let error = wide
            .run
            .step(&seams, &mut hooks)
            .expect_err("the record's own append fails");
        drop(hooks);
        let message = error.to_string();
        assert!(
            message.contains("merge_verification_charged")
                && message.contains("was entered and returned"),
            "{shape}: the step's error is the append error: {message}"
        );
        assert!(
            wide.run.warnings().iter().any(|warning| warning
                .contains("ends the command in place of what had ended the verification")
                && warning.contains("was made to fail")),
            "{shape}: a warning carries the verification's own error: {:?}",
            wide.run.warnings()
        );
        assert!(wide.run.fold().is_poisoned(), "{shape}");
        let (_, resumed) = wide
            .resume("inc-3", answering_two(), unlimited())
            .unwrap_or_else(|error| panic!("{shape}: the next process resumes: {error}"));
        let events = resumed.env.durable_events();
        assert_eq!(
            terminals_of(&events, SequenceId(2)),
            vec!["merge_verification_interrupted"],
            "{shape}: {:?}",
            kinds_of(&events)
        );
        if present {
            records_both_passes(&resumed, SequenceId(2));
        } else {
            left_to_recovery_with_unknown_spend(&resumed, shape);
        }
    }
}
