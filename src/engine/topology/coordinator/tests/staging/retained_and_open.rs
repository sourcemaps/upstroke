#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;
use super::{f_bounded_case, f_report};

fn f_retained_of_alpha(body: &TopologyEventBody) -> bool {
    matches!(
        body,
        TopologyEventBody::AttemptFinished { data }
            if data.key == TaskKey(0)
                && matches!(data.settlement, crate::topology::events::AttemptSettlement::Retained { .. })
    )
}

fn f_retained_retry(
    tag: &str,
    width: u32,
    act: FCheckoutAct,
) -> (Wide, Result<Progress, UpstrokeError>, FKept) {
    let tasks = f_one_task();
    let mut wide = Wide::started_with(
        tag,
        &tasks,
        width,
        WidePlans::default(),
        RecordingRunner::new().answering(wide_responder(&tasks, &[(0, 1)])),
    );
    f_keep_the_store(&wide);
    let root = wide.env.fixture.manager.execution_root().to_path_buf();
    let kept = Arc::new(std::sync::Mutex::new(None));
    let mut hooks = FHooks::over(&wide);
    {
        let kept = Arc::clone(&kept);
        hooks.on_fold.push((
            f_retained_of_alpha,
            Box::new(move || {
                let checkout = f_only_checkout_under(&root.join("tasks"));
                act(&checkout);
                *kept
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(f_files(&checkout));
            }),
        ));
    }
    let result = if width == 1 {
        let seams = wide.env.seams();
        f_step_to_error(&mut wide.run, &seams, &mut hooks)
    } else {
        let pipelines = wide.env.pipelines();
        wide.run
            .run_concurrently(&wide.env.seams(), &pipelines, &mut hooks, None)
    };
    drop(hooks);
    (wide, result, kept)
}

pub(super) fn a_retained_retry_over_a_pruned_populated_slot_refuses_and_keeps_the_generation_retained()
 {
    let mut cases = Vec::new();
    for width in [1_u32, 3] {
        let case = format!("width {width}");
        cases.push(f_bounded_case(format!("f-c2-retained {case}"), move || {
            let (wide, result, kept) = f_retained_retry(
                &format!("f-c2-retained-w{width}"),
                width,
                Box::new(f_prune_own_entry),
            );
            let events = wide.env.durable_events();
            let class = wide
                .run
                .fold()
                .task(TaskKey(0))
                .and_then(|task| task.generations.first())
                .map(|generation| generation.class.clone());
            let root = wide.env.fixture.manager.execution_root().to_path_buf();
            let before = kept
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
                .expect("the retained fold acted");
            let slot_kept = || {
                std::fs::read_dir(root.join("tasks"))
                    .is_ok_and(|mut entries| entries.next().is_some())
                    && f_files(&f_only_checkout_under(&root.join("tasks"))) == before
            };
            let outcome = match result {
                Err(UpstrokeError::RegistryRefused { message })
                    if message.contains("the retry of retained generation")
                        && message.contains("kept for the operator")
                        && kinds_of(&events).last() == Some(&"attempt_finished")
                        && wide.run.entitlements_held() == 0
                        && matches!(
                            class,
                            Some(crate::topology::fold::GenerationClass::RetainedIdle { .. })
                        )
                        && slot_kept() =>
                {
                    Ok(())
                }
                other => Err(format!(
                    "{other:?}, entitlements held {}, class {class:?}: {:?}",
                    wide.run.entitlements_held(),
                    kinds_of(&events)
                )),
            };
            (case, outcome)
        }));
    }
    f_report(&cases);
}

fn f_closed_worktree_missing_of_alpha(events: &[TopologyEvent]) -> bool {
    events.iter().any(|event| {
        matches!(
            &event.body,
            TopologyEventBody::GenerationClosed { data }
                if data.key == TaskKey(0)
                    && data.reason == crate::topology::events::GenerationCloseReason::WorktreeMissing
        )
    })
}

pub(super) fn a_retained_retry_over_a_whole_slot_that_no_longer_holds_its_tree_closes_and_scrubs() {
    for width in [1_u32, 3] {
        bounded(&format!("f-c2-retained-control width {width}"), move || {
            let (wide, result, _) = f_retained_retry(
                &format!("f-c2-retained-control-w{width}"),
                width,
                Box::new(|checkout| {
                    crate::workspace_manager::fixture::write_file(
                        &checkout.join("left-by-hand.txt"),
                        b"no longer the retained tree\n",
                    );
                    crate::workspace_manager::fixture::git(checkout, &["add", "left-by-hand.txt"]);
                }),
            );
            let progress = result.unwrap_or_else(|error| panic!("width {width}: {error}"));
            assert!(matches!(progress, Progress::Finished { .. }));
            assert!(
                f_closed_worktree_missing_of_alpha(&wide.env.durable_events()),
                "width {width}: a genuine mismatch in a whole registration closes as on master: {:?}",
                kinds_of(&wide.env.durable_events())
            );
        });
    }
}

pub(super) fn a_retained_retry_reading_residue_closes_and_scrubs_whatever_the_registration() {
    for width in [1_u32, 3] {
        bounded(&format!("f-c2-retained-residue width {width}"), move || {
            let (wide, result, _) = f_retained_retry(
                &format!("f-c2-retained-residue-w{width}"),
                width,
                Box::new(|checkout| {
                    let entry = f_entry_of(checkout);
                    crate::workspace_manager::fixture::write_file(&entry.join("index.lock"), b"");
                    crate::workspace_manager::fixture::remove_file(&entry.join("index"));
                }),
            );
            let progress = result.unwrap_or_else(|error| panic!("width {width}: {error}"));
            assert!(matches!(progress, Progress::Finished { .. }));
            assert!(
                f_closed_worktree_missing_of_alpha(&wide.env.durable_events()),
                "width {width}: residue closes and scrubs as before: {:?}",
                kinds_of(&wide.env.durable_events())
            );
        });
    }
}

pub(super) fn an_open_generation_continued_live_over_a_pruned_populated_slot_is_kept_and_refused() {
    bounded("f-c2-open-live", || {
        let tasks = f_one_task();
        let wide = f_open_generation_left("f-c2-open-live");
        let (_, mut wide) = wide
            .resume(
                "inc-2",
                RecordingRunner::new().answering(wide_responder(&tasks, &[])),
                crate::engine::topology::select::Ceiling::unlimited(),
            )
            .expect("step (g) recreates the open generation");
        let root = wide.env.fixture.manager.execution_root().to_path_buf();
        let checkout = f_only_checkout_under(&root.join("tasks"));
        crate::workspace_manager::fixture::write_file(
            &checkout.join("untracked.txt"),
            b"the operator's file\n",
        );
        f_prune_own_entry(&checkout);
        let before = f_files(&checkout);
        let appended = wide.env.durable_events().len();
        let mut hooks = wide.env.hooks();
        let seams = wide.env.seams();
        let result = f_step_to_error(&mut wide.run, &seams, &mut hooks);
        drop(hooks);
        f_registry_refused(
            result,
            &["the reuse of generation 0", "kept for the operator"],
            &wide,
        );
        assert_eq!(
            wide.env.durable_events().len(),
            appended,
            "nothing is appended"
        );
        assert!(matches!(
            wide.run
                .fold()
                .task(TaskKey(0))
                .and_then(|task| task.generations.first())
                .map(|generation| generation.class.clone()),
            Some(crate::topology::fold::GenerationClass::OpenNoAttempt)
        ));
        assert_eq!(f_files(&checkout), before, "the slot and its file are kept");
    });
}
