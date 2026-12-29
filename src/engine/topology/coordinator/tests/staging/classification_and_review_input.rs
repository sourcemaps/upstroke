#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;
use super::{f_bounded_case, f_report, f_unavailable_of_gamma, f_unstaging};

fn f_prune_whole(base: &std::path::Path, checkout: &std::path::Path) {
    let pointer = checkout.join(".git");
    let bytes = std::fs::read(&pointer).expect("the checkout's .git");
    crate::workspace_manager::fixture::remove_file(&pointer);
    crate::workspace_manager::fixture::git(base, &["worktree", "prune", "--expire=now"]);
    crate::workspace_manager::fixture::write_file(&pointer, &bytes);
}

fn f_cls_tasks() -> [WideTask; 3] {
    [
        WideTask::deleting_every_tracked_file("beta"),
        WideTask::independent("alpha"),
        WideTask::hinted("gamma", &["src/gamma/"], "a.txt"),
    ]
}

fn f_stale_tasks() -> [WideTask; 3] {
    [
        WideTask::independent("beta"),
        WideTask::independent("alpha"),
        WideTask::independent("gamma"),
    ]
}

fn f_rejected_conflict_of_gamma(events: &[TopologyEvent]) -> bool {
    events.iter().any(|event| {
        matches!(
            &event.body,
            TopologyEventBody::MergeRejected { data }
                if data.candidate.key == TaskKey(2)
                    && matches!(
                        data.disposition,
                        crate::topology::events::RejectionDisposition::Conflict { .. }
                    )
        )
    })
}

fn f_gamma_queued(tag: &str, tasks: &[WideTask], runner: RecordingRunner) -> Wide {
    let mut wide = Wide::durable(tag, tasks, 3, WidePlans::default(), holding(tasks, &[]));
    let mut hooks = FHooks::over(&wide);
    hooks.effects.fail_at = Some((F_PICK, FPhase::Before));
    let pipelines = wide.env.pipelines();
    let held = Arc::clone(&wide.env.runner);
    let mut scheduler = if tasks.len() == 3 {
        Scheduler::scripted(&held, Box::new(alpha_waits_for_gammas_integration))
    } else {
        Scheduler::first(&held)
    };
    let ended = wide.run.run_concurrently(
        &wide.env.seams(),
        &pipelines,
        &mut hooks,
        Some(&mut scheduler),
    );
    drop(scheduler);
    drop(hooks);
    assert!(
        ended.is_err(),
        "the first command ends at gamma's pick: {:?}",
        kinds_of(&wide.env.durable_events())
    );
    assert!(f_verification_started_of_gamma(&wide.env.durable_events()).is_empty());
    let (_, resumed) = wide
        .resume(
            "inc-2",
            runner,
            crate::engine::topology::select::Ceiling::unlimited(),
        )
        .expect("the run resumes with gamma's stale candidate queued");
    resumed
}

fn f_delete_staging_index_at_the_classification(hooks: &mut FHooks, root: PathBuf, rewrite: bool) {
    hooks.effects.before_access.push((
        F_PICK,
        FPhase::Before,
        Box::new(move |_| {
            let checkout = f_only_checkout_under(&root.join("merge"));
            crate::workspace_manager::fixture::remove_file(&f_entry_of(&checkout).join("index"));
            if rewrite {
                crate::workspace_manager::fixture::git(&checkout, &["read-tree", "HEAD"]);
            }
        }),
    ));
}

fn f_cls_run_width_three(tag: &'static str, concurrency: bool) {
    bounded(tag, move || {
        let tasks = f_cls_tasks();
        let mut wide = Wide::durable(tag, &tasks, 3, WidePlans::default(), holding(&tasks, &[]));
        let root = wide.env.fixture.manager.execution_root().to_path_buf();
        let mut hooks = FHooks::over(&wide);
        f_delete_staging_index_at_the_classification(&mut hooks, root, false);
        let pipelines = wide.env.pipelines();
        let runner = Arc::clone(&wide.env.runner);
        let mut scheduler =
            Scheduler::scripted(&runner, Box::new(alpha_waits_for_gammas_integration));
        let result = wide.run.run_concurrently(
            &wide.env.seams(),
            &pipelines,
            &mut hooks,
            Some(&mut scheduler),
        );
        drop(scheduler);
        drop(hooks);
        f_registry_refused(result, &["classification", "index"], &wide);
        let events = wide.env.durable_events();
        assert!(
            f_verification_started_of_gamma(&events).is_empty(),
            "nothing is appended for gamma's sequence: {:?}",
            kinds_of(&events)
        );
        assert!(!f_rejected_conflict_of_gamma(&events));
        if concurrency {
            assert!(
                wide.run.discarded() >= 1,
                "the live attempt's completion is discarded: {}",
                wide.run.discarded()
            );
            assert!(
                !wide
                    .run
                    .warnings()
                    .iter()
                    .any(|warning| warning.contains("classification")),
                "{:?}",
                wide.run.warnings()
            );
        }
        let resumed = f_finish(wide, "inc-2", &tasks);
        let events = resumed.env.durable_events();
        assert!(
            f_rejected_conflict_of_gamma(&events),
            "the next resume integrates gamma again and rejects the conflict: {:?}",
            kinds_of(&events)
        );
        if concurrency {
            assert!(
                events.iter().any(|event| matches!(
                    &event.body,
                    TopologyEventBody::AttemptInterrupted { data } if data.key == TaskKey(1)
                )),
                "the attempt the refusal cancelled is settled interrupted: {:?}",
                kinds_of(&events)
            );
        }
    });
}

pub(super) fn a_stale_conflict_read_through_a_deleted_staging_index_ends_the_command_at_width_three()
 {
    f_cls_run_width_three("f-cls-run-width-three", false);
}

pub(super) fn a_classification_refused_beside_a_live_attempt_cancels_it_and_the_resume_integrates_again()
 {
    f_cls_run_width_three("f-conc-5-classification", true);
}

pub(super) fn a_stale_conflict_read_through_a_deleted_staging_index_ends_the_step_at_width_one() {
    bounded("f-cls-run-width-one", move || {
        let tasks = f_cls_tasks();
        let mut wide = f_gamma_queued(
            "f-cls-run-width-one",
            &tasks,
            RecordingRunner::new().answering(wide_responder(&tasks, &[])),
        );
        let root = wide.env.fixture.manager.execution_root().to_path_buf();
        let mut hooks = FHooks::over(&wide);
        f_delete_staging_index_at_the_classification(&mut hooks, root, false);
        let seams = wide.env.seams();
        let result = f_step_to_error(&mut wide.run, &seams, &mut hooks);
        drop(hooks);
        f_registry_refused(result, &["classification", "index"], &wide);
        assert!(f_verification_started_of_gamma(&wide.env.durable_events()).is_empty());
        let resumed = f_finish(wide, "inc-3", &tasks);
        assert!(f_rejected_conflict_of_gamma(&resumed.env.durable_events()));
    });
}

pub(super) fn a_staging_index_written_again_before_the_classification_reads_as_already_present() {
    bounded("f-residual-iii", move || {
        let tasks = f_cls_tasks();
        let mut wide = Wide::durable(
            "f-residual-iii",
            &tasks,
            3,
            WidePlans::default(),
            holding(&tasks, &[]),
        );
        let root = wide.env.fixture.manager.execution_root().to_path_buf();
        let mut hooks = FHooks::over(&wide);
        f_delete_staging_index_at_the_classification(&mut hooks, root, true);
        let pipelines = wide.env.pipelines();
        let runner = Arc::clone(&wide.env.runner);
        let mut scheduler =
            Scheduler::scripted(&runner, Box::new(alpha_waits_for_gammas_integration));
        let progress = wide
            .run
            .run_concurrently(
                &wide.env.seams(),
                &pipelines,
                &mut hooks,
                Some(&mut scheduler),
            )
            .expect("R-REWRITE: the rewritten index reads whole and the run goes on");
        drop(scheduler);
        drop(hooks);
        assert!(
            matches!(progress, Progress::Finished { .. }),
            "{progress:?}"
        );
        let events = wide.env.durable_events();
        assert!(
            events.iter().any(|event| matches!(
                &event.body,
                TopologyEventBody::MergeVerificationStarted { data }
                    if data.candidate.key == TaskKey(2)
                        && data.basis == crate::topology::events::VerificationBasis::AlreadyPresent
            )),
            "the conflict reads as an empty pick, not seen by any check: {:?}",
            kinds_of(&events)
        );
        assert!(!f_rejected_conflict_of_gamma(&events));
    });
}

fn f_prune_staging_when_gamma_verification_starts(
    hooks: &mut FHooks,
    root: PathBuf,
    base: PathBuf,
) {
    hooks.on_fold.push((
        |body| {
            matches!(
                body,
                TopologyEventBody::MergeVerificationStarted { data } if data.candidate.key == TaskKey(2)
            )
        },
        Box::new(move || {
            let checkout = f_only_checkout_under(&root.join("merge"));
            f_prune_whole(&base, &checkout);
        }),
    ));
}

pub(super) fn a_verification_whose_staging_entry_is_pruned_before_its_diff_ends_resumably_at_width_three()
 {
    bounded("f-p1-verify-width-three", move || {
        let tasks = f_stale_tasks();
        let mut wide = Wide::durable(
            "f-p1-verify-width-three",
            &tasks,
            3,
            WidePlans::default(),
            holding(&tasks, &[]),
        );
        let root = wide.env.fixture.manager.execution_root().to_path_buf();
        let base = wide.env.fixture.base.clone();
        let mut hooks = FHooks::over(&wide);
        f_prune_staging_when_gamma_verification_starts(&mut hooks, root, base);
        let pipelines = wide.env.pipelines();
        let runner = Arc::clone(&wide.env.runner);
        let mut scheduler =
            Scheduler::scripted(&runner, Box::new(alpha_waits_for_gammas_integration));
        let result = wide.run.run_concurrently(
            &wide.env.seams(),
            &pipelines,
            &mut hooks,
            Some(&mut scheduler),
        );
        drop(scheduler);
        drop(hooks);
        f_registry_refused(result, &["merge", "worktree registration failed"], &wide);
        let events = wide.env.durable_events();
        let started = f_verification_started_of_gamma(&events);
        assert_eq!(started.len(), 1, "{:?}", kinds_of(&events));
        assert_eq!(
            kinds_of(&events).last(),
            Some(&"merge_verification_started"),
            "nothing after merge_verification_started"
        );
        let refused = started.first().copied().expect("one sequence");
        let resumed = f_finish(wide, "inc-2", &tasks);
        f_interrupted_and_verified_again(&resumed, refused);
    });
}

pub(super) fn a_verification_whose_staging_entry_is_pruned_before_its_diff_ends_resumably_at_width_one()
 {
    bounded("f-p1-verify-width-one", move || {
        let tasks = f_stale_tasks();
        let mut wide = f_gamma_queued(
            "f-p1-verify-width-one",
            &tasks,
            RecordingRunner::new().answering(wide_responder(&tasks, &[])),
        );
        f_keep_the_store(&wide);
        let root = wide.env.fixture.manager.execution_root().to_path_buf();
        let base = wide.env.fixture.base.clone();
        let mut hooks = FHooks::over(&wide);
        f_prune_staging_when_gamma_verification_starts(&mut hooks, root, base);
        let seams = wide.env.seams();
        let result = f_step_to_error(&mut wide.run, &seams, &mut hooks);
        drop(hooks);
        f_registry_refused(result, &["merge", "worktree registration failed"], &wide);
        let events = wide.env.durable_events();
        let refused = f_verification_started_of_gamma(&events)
            .last()
            .copied()
            .expect("gamma's verification started");
        assert_eq!(
            kinds_of(&events).last(),
            Some(&"merge_verification_started")
        );
        let resumed = f_finish(wide, "inc-3", &tasks);
        f_interrupted_and_verified_again(&resumed, refused);
    });
}

/// Gamma's candidate is stale, Git refuses the repository's `merge.conflictStyle`, and a light tag
/// called `CHERRY_PICK_HEAD` stands on the candidate. The pick stops before it starts. The step ends
/// with the pick's own error, and gamma is neither verified nor merged. Once the setting is gone, the
/// next resume merges gamma with its change.
pub(super) fn a_pick_that_never_started_beside_a_tag_on_its_candidate_is_picked_again_on_resume() {
    bounded("f-pick-never-started", move || {
        let tasks = f_stale_tasks();
        let mut wide = f_gamma_queued(
            "f-pick-never-started",
            &tasks,
            RecordingRunner::new().answering(wide_responder(&tasks, &[])),
        );
        let candidate = wide
            .env
            .durable_events()
            .into_iter()
            .find_map(|event| match event.body {
                TopologyEventBody::TaskCandidateCreated { data }
                    if data.candidate.key == TaskKey(2) =>
                {
                    Some(data.candidate.commit_sha)
                }
                _ => None,
            })
            .expect("gamma's candidate");
        crate::workspace_manager::fixture::git(
            &wide.env.fixture.base,
            &["tag", "CHERRY_PICK_HEAD", candidate.as_str()],
        );
        crate::workspace_manager::fixture::git(
            &wide.env.fixture.base,
            &["config", "merge.conflictStyle", "neither"],
        );
        let mut hooks = FHooks::over(&wide);
        let seams = wide.env.seams();
        let error = f_step_to_error(&mut wide.run, &seams, &mut hooks)
            .expect_err("gamma's pick never started");
        drop(hooks);
        assert!(
            error.to_string().contains("merge.conflictstyle"),
            "the pick's own error: {error}"
        );
        let events = wide.env.durable_events();
        assert!(
            f_verification_started_of_gamma(&events).is_empty()
                && !events.iter().any(|event| task_merged_of_gamma(&event.body)),
            "gamma is neither verified nor merged: {:?}",
            kinds_of(&events)
        );

        crate::workspace_manager::fixture::git(
            &wide.env.fixture.base,
            &["config", "--unset", "merge.conflictStyle"],
        );
        let resumed = f_finish(wide, "inc-3", &tasks);
        let events = resumed.env.durable_events();
        assert!(
            events.iter().any(|event| task_merged_of_gamma(&event.body)),
            "the next resume merges gamma: {:?}",
            kinds_of(&events)
        );
        let merged = crate::workspace_manager::fixture::git(
            &resumed.env.fixture.base,
            &[
                "ls-tree",
                "-r",
                "--name-only",
                &resumed.env.head(&resumed.run),
            ],
        );
        assert!(
            merged.lines().any(|name| name == tasks[2].writes),
            "with its change: {merged}"
        );
    });
}

/// Right after gamma's verification is recorded, the staging checkout's entry is pruned and the
/// object-format question of the diff's ID check starts to fail. The step ends as a registry refusal
/// and records nothing more, and the next resume verifies gamma again.
#[cfg(unix)]
pub(super) fn a_format_question_failing_over_a_pruned_staging_entry_ends_resumably() {
    let Some(fails) = std::env::var_os(crate::workspace_manager::fixture::FORMAT_QUESTION_FAILS)
        .map(PathBuf::from)
    else {
        return;
    };
    bounded("f-format-question", move || {
        let tasks = f_stale_tasks();
        let mut wide = f_gamma_queued(
            "f-format-question",
            &tasks,
            RecordingRunner::new().answering(wide_responder(&tasks, &[])),
        );
        f_keep_the_store(&wide);
        let root = wide.env.fixture.manager.execution_root().to_path_buf();
        let base = wide.env.fixture.base.clone();
        let marker = fails.clone();
        let mut hooks = FHooks::over(&wide);
        hooks.on_fold.push((
            |body| {
                matches!(
                    body,
                    TopologyEventBody::MergeVerificationStarted { data } if data.candidate.key == TaskKey(2)
                )
            },
            Box::new(move || {
                f_prune_whole(&base, &f_only_checkout_under(&root.join("merge")));
                crate::workspace_manager::fixture::write_file(&marker, b"");
            }),
        ));
        let seams = wide.env.seams();
        let result = f_step_to_error(&mut wide.run, &seams, &mut hooks);
        drop(hooks);
        crate::workspace_manager::fixture::remove_file(&fails);
        f_registry_refused(
            result,
            &[
                "merge",
                "worktree registration failed",
                "--show-object-format",
            ],
            &wide,
        );
        let events = wide.env.durable_events();
        let refused = f_verification_started_of_gamma(&events)
            .last()
            .copied()
            .expect("gamma's verification started");
        assert_eq!(
            kinds_of(&events).last(),
            Some(&"merge_verification_started"),
            "nothing after merge_verification_started"
        );
        let resumed = f_finish(wide, "inc-3", &tasks);
        f_interrupted_and_verified_again(&resumed, refused);
    });
}

fn f_removing(name: &'static str) -> FCheckoutAct {
    Box::new(move |checkout| {
        crate::workspace_manager::fixture::remove_file(&f_entry_of(checkout).join(name));
    })
}

fn f_pruning(base: PathBuf) -> FCheckoutAct {
    Box::new(move |checkout| f_prune_whole(&base, checkout))
}

fn f_corrupting() -> FCheckoutAct {
    Box::new(|checkout| {
        crate::workspace_manager::fixture::write_file(
            &f_entry_of(checkout).join("index"),
            b"a corrupt index",
        );
    })
}

fn f_verify_width_three(
    tag: &str,
    tasks: &[WideTask],
    keeper: bool,
    policy: FPolicy,
) -> (Wide, Result<Progress, UpstrokeError>) {
    let mut wide = Wide::durable(tag, tasks, 3, WidePlans::default(), holding(tasks, &[]));
    if keeper {
        f_keep_the_store(&wide);
    }
    let mut hooks = wide.env.hooks();
    let mut pipelines = wide.env.pipelines();
    pipelines.input_policy = Arc::new(policy);
    let runner = Arc::clone(&wide.env.runner);
    let mut scheduler = if tasks.len() == 3 {
        Scheduler::scripted(&runner, Box::new(alpha_waits_for_gammas_integration))
    } else {
        Scheduler::first(&runner)
    };
    let result = wide.run.run_concurrently(
        &wide.env.seams(),
        &pipelines,
        &mut hooks,
        Some(&mut scheduler),
    );
    drop(scheduler);
    drop(hooks);
    (wide, result)
}

fn f_verify_width_one(
    tag: &str,
    tasks: &[WideTask],
    keeper: bool,
    policy: FPolicy,
) -> (Wide, Result<Progress, UpstrokeError>) {
    let mut wide = f_gamma_queued(
        tag,
        tasks,
        RecordingRunner::new().answering(wide_responder(tasks, &[])),
    );
    if keeper {
        f_keep_the_store(&wide);
    }
    let mut hooks = wide.env.hooks();
    let seams = crate::engine::topology::run::RunSeams {
        input_policy: &policy,
        ..wide.env.seams()
    };
    let result = f_step_to_error(&mut wide.run, &seams, &mut hooks);
    drop(hooks);
    (wide, result)
}

fn f_two_stale_tasks() -> [WideTask; 2] {
    [
        WideTask::independent("beta"),
        WideTask::independent("gamma"),
    ]
}

fn f_policy_cases(width: usize) -> Vec<(String, Result<(), String>)> {
    let what = if width == 3 {
        "f-c1-4-width-three"
    } else {
        "f-c1-4-width-one"
    };
    let mut cases = Vec::new();
    let shapes: [(&str, bool, bool, Option<&'static str>); 4] = [
        ("pruned whole, the store kept", true, true, None),
        ("pruned whole, the store gone", false, false, None),
        ("HEAD removed", true, true, Some("HEAD")),
        ("commondir removed", true, true, Some("commondir")),
    ];
    for (index, (label, alpha, keeper, name)) in shapes.into_iter().enumerate() {
        cases.push(f_bounded_case(format!("{what} {label}"), move || {
            let three = f_stale_tasks();
            let two = f_two_stale_tasks();
            let tag = format!("f-c1-4-w{width}-{index}");
            let tasks: &[WideTask] = if alpha { &three } else { &two };
            let act_for = move |base: PathBuf| -> FCheckoutAct {
                match name {
                    Some(name) => f_removing(name),
                    None => f_pruning(base),
                }
            };
            let (wide, result) = if width == 3 {
                let mut wide =
                    Wide::durable(&tag, tasks, 3, WidePlans::default(), holding(tasks, &[]));
                let policy = FPolicy::acting("merge", act_for(wide.env.fixture.base.clone()));
                if keeper {
                    f_keep_the_store(&wide);
                }
                let mut hooks = wide.env.hooks();
                let mut pipelines = wide.env.pipelines();
                pipelines.input_policy = Arc::new(policy);
                let runner = Arc::clone(&wide.env.runner);
                let mut scheduler = if alpha {
                    Scheduler::scripted(&runner, Box::new(alpha_waits_for_gammas_integration))
                } else {
                    Scheduler::first(&runner)
                };
                let result = wide.run.run_concurrently(
                    &wide.env.seams(),
                    &pipelines,
                    &mut hooks,
                    Some(&mut scheduler),
                );
                drop(scheduler);
                drop(hooks);
                (wide, result)
            } else {
                let mut wide = f_gamma_queued(
                    &tag,
                    tasks,
                    RecordingRunner::new().answering(wide_responder(tasks, &[])),
                );
                let policy = FPolicy::acting("merge", act_for(wide.env.fixture.base.clone()));
                if keeper {
                    f_keep_the_store(&wide);
                }
                let mut hooks = wide.env.hooks();
                let seams = crate::engine::topology::run::RunSeams {
                    input_policy: &policy,
                    ..wide.env.seams()
                };
                let result = f_step_to_error(&mut wide.run, &seams, &mut hooks);
                drop(hooks);
                (wide, result)
            };
            let outcome = match result {
                Err(UpstrokeError::RegistryRefused { message })
                    if message.contains("is not used")
                        && message.contains("merge")
                        && !kinds_of(&wide.env.durable_events())
                            .contains(&"merge_verification_unavailable") =>
                {
                    Ok(())
                }
                other => Err(format!(
                    "{other:?}: {:?}",
                    kinds_of(&wide.env.durable_events())
                )),
            };
            (label.to_owned(), outcome)
        }));
    }
    cases
}

pub(super) fn a_review_input_read_failing_in_a_staging_checkout_whose_registration_is_not_whole_is_refused_at_width_three()
 {
    f_report(&f_policy_cases(3));
}

pub(super) fn a_review_input_read_failing_in_a_staging_checkout_whose_registration_is_not_whole_is_refused_at_width_one()
 {
    f_report(&f_policy_cases(1));
}

pub(super) fn a_review_input_git_error_in_a_whole_staging_registration_settles_an_outage_at_both_widths()
 {
    for width in [3, 1] {
        bounded(&format!("f-c1-4-control width {width}"), move || {
            let tasks = f_stale_tasks();
            let policy = FPolicy::acting("merge", f_corrupting());
            let tag = format!("f-c1-4-control-w{width}");
            let (wide, result) = if width == 3 {
                f_verify_width_three(&tag, &tasks, false, policy)
            } else {
                f_verify_width_one(&tag, &tasks, false, policy)
            };
            let progress = result.unwrap_or_else(|error| panic!("width {width}: {error}"));
            assert!(
                matches!(progress, Progress::Finished { .. }),
                "width {width}"
            );
            let events = wide.env.durable_events();
            assert!(
                f_unavailable_of_gamma(&events),
                "width {width}: a corrupt index in a whole registration is an outage: {:?}",
                kinds_of(&events)
            );
        });
    }
}

fn f_answer_case(width: usize, delete: bool) -> (Wide, Result<Progress, UpstrokeError>) {
    let tasks = f_stale_tasks();
    let policy = FPolicy::acting("merge", f_unstaging(delete));
    let tag = format!("f-c1-4-answer-w{width}-{delete}");
    if width == 3 {
        f_verify_width_three(&tag, &tasks, false, policy)
    } else {
        f_verify_width_one(&tag, &tasks, false, policy)
    }
}

pub(super) fn a_review_input_problem_read_through_a_deleted_staging_index_is_refused_not_hidden() {
    let mut cases = Vec::new();
    for width in [3, 1] {
        let case = format!("width {width}");
        cases.push(f_bounded_case(format!("f-c1-4-answer {case}"), move || {
            let (wide, result) = f_answer_case(width, true);
            let outcome = match result {
                Err(UpstrokeError::RegistryRefused { message })
                    if message.contains("the verification's review-input read")
                        && message.contains("index") =>
                {
                    Ok(())
                }
                other => Err(format!(
                    "{other:?}: {:?}",
                    kinds_of(&wide.env.durable_events())
                )),
            };
            (case, outcome)
        }));
    }
    f_report(&cases);
}

pub(super) fn a_review_input_problem_in_a_whole_staging_registration_is_a_review_input_failure() {
    for width in [3, 1] {
        bounded(&format!("f-c1-4-answer-control width {width}"), move || {
            let (wide, result) = f_answer_case(width, false);
            let progress = result.unwrap_or_else(|error| panic!("width {width}: {error}"));
            assert!(
                matches!(progress, Progress::Finished { .. }),
                "width {width}"
            );
            let events = wide.env.durable_events();
            assert!(
                !events.iter().any(|event| task_merged_of_gamma(&event.body)),
                "width {width}: the unstaged change is a review-input failure, and gamma is \
                 not published: {:?}",
                kinds_of(&events)
            );
        });
    }
}

pub(super) fn a_review_input_read_over_a_lost_shared_index_settles_an_outage() {
    bounded("f-residual-i", || {
        let tasks = f_stale_tasks();
        let policy = FPolicy::acting(
            "merge",
            Box::new(|checkout| {
                crate::workspace_manager::fixture::git(
                    checkout,
                    &["update-index", "--split-index"],
                );
                let entry = f_entry_of(checkout);
                let shared: Vec<PathBuf> = std::fs::read_dir(&entry)
                    .expect("the entry")
                    .map(|found| found.expect("an entry").path())
                    .filter(|path| {
                        path.file_name()
                            .and_then(std::ffi::OsStr::to_str)
                            .is_some_and(|name| name.starts_with("sharedindex."))
                    })
                    .collect();
                assert!(!shared.is_empty(), "the split index wrote its shared file");
                for path in shared {
                    crate::workspace_manager::fixture::remove_file(&path);
                }
            }),
        );
        let (wide, result) = f_verify_width_three("f-residual-i", &tasks, false, policy);
        let progress = result.expect("R-OUTSIDE: the check reads whole and the outage settles");
        assert!(matches!(progress, Progress::Finished { .. }));
        assert!(
            f_unavailable_of_gamma(&wide.env.durable_events()),
            "{:?}",
            kinds_of(&wide.env.durable_events())
        );
    });
}
