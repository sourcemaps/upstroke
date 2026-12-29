#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(in super::super) fn with_live_run<R>(
    fixture: &Fixture,
    harness: &Arc<Mutex<HookHarness>>,
    ceiling: crate::engine::topology::select::Ceiling,
    adapters: &crate::engine::topology::scaffold::ScaffoldAdapters,
    body: impl FnOnce(
        &mut crate::engine::topology::run::TopologyRun,
        &crate::engine::topology::run::RunSeams<'_>,
        &mut dyn TopologyHooks,
    ) -> R,
) -> R {
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(harness));
    with_live_run_hooked(fixture, &mut hooks, ceiling, adapters, body)
}

pub(in super::super) fn with_live_run_hooked<R>(
    fixture: &Fixture,
    hooks: &mut dyn TopologyHooks,
    ceiling: crate::engine::topology::select::Ceiling,
    adapters: &crate::engine::topology::scaffold::ScaffoldAdapters,
    body: impl FnOnce(
        &mut crate::engine::topology::run::TopologyRun,
        &crate::engine::topology::run::RunSeams<'_>,
        &mut dyn TopologyHooks,
    ) -> R,
) -> R {
    use crate::engine::topology::run::{RunSeams, TopologyRun};

    let caps = vec![(
        crate::engine::topology::scaffold::AGENT.to_owned(),
        Caps {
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
    let (_recovered, handle) =
        resume_with_real_refs_hooked(fixture, hooks).expect("the planted state resumes");
    let mut run = TopologyRun::resumed(handle, fixture.inputs(), ceiling);
    let sleeper = RecordingSleeper::default();
    let manager = fixture.manager();
    let runner = RecordingRunner::editing();
    let paths = crate::rundir::RunPaths::with_private_root(
        &fixture.repo_root,
        &fixture.started.run_id,
        &fixture.private_root,
    );
    paths.create().expect("the run directories are creatable");
    let plans = crate::engine::assembly::FrozenPlans {
        adapters,
        paths: &paths,
        gates: &[],
        pools: &[],
        caps: &caps,
        worker_timeout: Duration::from_secs(300),
        decisions: &[],
    };
    let seams = RunSeams {
        manager: &manager,
        clock: &Frozen,
        sleeper: &sleeper,
        runner: &runner,
        adapters,
        paths: &paths,
        plans: &plans,
        reviews: &crate::engine::attempt::LegacyReviewPasses,
        input_policy: &crate::engine::attempt::LegacyReviewInputPolicy,
        answers: &crate::interaction::UnattendedAnswers,
        ids: &FixedIds,
        halts_run: false,
    };
    body(&mut run, &seams, hooks)
}

pub(in super::super) fn closed_generations(
    log: &[TopologyEvent],
) -> Vec<crate::topology::events::GenerationClosed> {
    log.iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::GenerationClosed { data } => Some(data.clone()),
            _ => None,
        })
        .collect()
}

pub(in super::super) fn finished_events(log: &[TopologyEvent]) -> Vec<RunFinished4> {
    log.iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::RunFinished { data } => Some(data.clone()),
            _ => None,
        })
        .collect()
}

pub(in super::super) fn parked_settlement(attempt: u32, question: &str) -> TopologyEventBody {
    attempt_finished(
        attempt,
        AttemptSettlement::Closed {
            transition: SettlementTransition::Parked {
                question: crate::topology::events::FrozenQuestion {
                    id: crate::ir::QuestionId(question.to_owned()),
                    key: ALPHA,
                    kind: crate::ir::QuestionKind::Unblock,
                    context: "the worker asked a person".to_owned(),
                    options: crate::engine::coordinator::topology_question_options(
                        crate::ir::QuestionKind::Unblock,
                    ),
                },
            },
            lease: LeaseDisposition::PredictedReleased,
        },
    )
}

pub(in super::super) fn with_live_run_hooked_runner<R>(
    fixture: &Fixture,
    harness: &Arc<Mutex<HookHarness>>,
    ceiling: crate::engine::topology::select::Ceiling,
    adapters: &crate::engine::topology::scaffold::ScaffoldAdapters,
    runner: &dyn Runner,
    body: impl FnOnce(
        &mut crate::engine::topology::run::TopologyRun,
        &crate::engine::topology::run::RunSeams<'_>,
        &mut dyn TopologyHooks,
    ) -> R,
) -> R {
    use crate::engine::topology::run::{RunSeams, TopologyRun};

    let mut hooks = HarnessTopologyHooks::new(Arc::clone(harness));
    let (_recovered, handle) =
        resume_with_real_refs_hooked(fixture, &mut hooks).expect("the planted state resumes");
    let mut run = TopologyRun::resumed(handle, fixture.inputs(), ceiling);
    let sleeper = RecordingSleeper::default();
    let manager = fixture.manager();
    let paths = crate::rundir::RunPaths::with_private_root(
        &fixture.repo_root,
        &fixture.started.run_id,
        &fixture.private_root,
    );
    paths.create().expect("the run directories are creatable");
    let plans = crate::engine::assembly::FrozenPlans {
        adapters,
        paths: &paths,
        gates: &[],
        pools: &[],
        caps: &[],
        worker_timeout: Duration::from_secs(300),
        decisions: &[],
    };
    let seams = RunSeams {
        manager: &manager,
        clock: &Frozen,
        sleeper: &sleeper,
        runner,
        adapters,
        paths: &paths,
        plans: &plans,
        reviews: &crate::engine::attempt::LegacyReviewPasses,
        input_policy: &crate::engine::attempt::LegacyReviewInputPolicy,
        answers: &crate::interaction::UnattendedAnswers,
        ids: &FixedIds,
        halts_run: false,
    };
    body(&mut run, &seams, &mut hooks)
}

pub(in super::super) fn referenced_objects(fixture: &Fixture) -> Vec<String> {
    use crate::workspace_manager::fixture::git;
    let manager = fixture.manager();
    let namespace = crate::engine::topology::candidate::run_namespace(RUN_ID);
    let mut objects: Vec<String> = manager
        .refs_under(&namespace)
        .expect("refs")
        .into_iter()
        .map(|(_, oid)| oid)
        .collect();
    for slot in manager.intents().expect("intents") {
        let worktree = manager.slot_path(&slot);
        if worktree.join(".git").exists() {
            objects.push(git(&worktree, &["rev-parse", "HEAD"]));
        }
    }
    objects.sort();
    objects.dedup();
    objects
}

pub(in super::super) fn slots_present(
    manager: &crate::workspace_manager::WorkspaceManager,
    namespace: &str,
    is: fn(&crate::workspace_manager::Slot) -> bool,
) -> u32 {
    let mut seen: std::collections::BTreeSet<PathBuf> = manager
        .intents()
        .expect("intents")
        .into_iter()
        .filter(is)
        .map(|slot| manager.slot_path(&slot))
        .collect();
    if let Ok(entries) = std::fs::read_dir(manager.execution_root().join(namespace)) {
        seen.extend(entries.flatten().map(|entry| entry.path()));
    }
    u32::try_from(seen.len()).expect("a small count")
}

pub(in super::super) fn files_ending_with(dir: &Path, suffix: &str) -> u32 {
    let count = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| entry.file_name().to_string_lossy().ends_with(suffix))
                .count()
        })
        .unwrap_or(0);
    u32::try_from(count).expect("a small count")
}

pub(in super::super) fn files_under(dir: &Path) -> u32 {
    fn walk(dir: &Path, count: &mut u32) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, count);
            } else {
                *count += 1;
            }
        }
    }
    let mut count = 0;
    walk(dir, &mut count);
    count
}

pub(in super::super) fn store_objects(repo_root: &Path) -> Vec<String> {
    use crate::workspace_manager::fixture::git;
    let mut objects: Vec<String> = git(
        repo_root,
        &[
            "cat-file",
            "--batch-all-objects",
            "--batch-check=%(objectname)",
        ],
    )
    .lines()
    .map(|line| line.trim().to_owned())
    .filter(|line| !line.is_empty())
    .collect();
    objects.sort();
    objects
}

pub(in super::super) fn plant_unreachable_object(fixture: &Fixture, tag: &str) -> String {
    use crate::workspace_manager::fixture::{git, write_file};
    let path = fixture.private_root.join(format!("orphan-{tag}.txt"));
    write_file(
        &path,
        format!(
            "an object nothing references: {tag} {}\n",
            std::process::id()
        )
        .as_bytes(),
    );
    let object = git(
        &fixture.repo_root,
        &["hash-object", "-w", &path.to_string_lossy()],
    )
    .trim()
    .to_owned();
    assert!(
        crate::workspace_manager::unreachable_objects(&fixture.repo_root)
            .expect("fsck")
            .contains(&object),
        "the planted object is unreachable"
    );
    object
}
