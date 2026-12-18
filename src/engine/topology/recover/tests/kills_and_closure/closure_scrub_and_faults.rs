#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_a_live_worktree_missing_close_reclaims_the_generations_worktree_and_intent() {
    use crate::engine::topology::select::Ceiling;

    let fixture = Fixture::healthy("closure-live-close-scrub");
    let harness = harness();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::erroring();
    let manager = fixture.manager();
    let slot = crate::engine::topology::dispatch::task_slot(ALPHA, GEN);
    let worktree = manager.slot_path(&slot);

    with_live_run(
        &fixture,
        &harness,
        Ceiling::unlimited(),
        &adapters,
        |run, seams, hooks| {
            let first = run.step(seams, hooks).expect("the first attempt settles");
            assert!(
                matches!(
                    first,
                    Progress::Settled {
                        accepted: false,
                        ..
                    }
                ),
                "{first:?}"
            );
            assert!(run.fold().ready_retry(ALPHA), "the generation is retained");
            assert!(worktree.exists());

            let git_file = std::fs::read_to_string(worktree.join(".git"))
                .expect("a linked worktree's .git file");
            let git_dir = PathBuf::from(
                git_file
                    .trim()
                    .strip_prefix("gitdir: ")
                    .expect("the .git file names the worktree's git dir"),
            );
            crate::workspace_manager::fixture::write_file(&git_dir.join("index.lock"), b"");

            let second = run
                .step(seams, hooks)
                .expect("the retry finds the residue and closes");
            assert_eq!(
                second,
                Progress::GenerationClosed { key: ALPHA },
                "the verification fails and the generation closes instead of retrying"
            );
            assert!(
                !worktree.exists(),
                "the live `Close` arm removes the closed generation's worktree (R9: pruned, \
                 forced, with its administrative residue)"
            );
            assert!(
                !manager.intents().expect("intents").contains(&slot),
                "and its durable intent, which `G4G` measured still present after a live close"
            );
            let closed =
                closed_generations(&TopologyFold::parse_log(&fixture.log_bytes()).expect("parses"));
            assert_eq!(closed.len(), 1);
            assert_eq!(
                closed[0].reason,
                crate::topology::events::GenerationCloseReason::WorktreeMissing
            );

            let third = run
                .step(seams, hooks)
                .expect("the next iteration dispatches afresh");
            assert!(
                matches!(third, Progress::Settled { key: ALPHA, .. }),
                "{third:?}"
            );
        },
    );
    let dispatches: Vec<u32> = TopologyFold::parse_log(&fixture.log_bytes())
        .expect("parses")
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::TaskDispatched { data } => Some(data.generation.0),
            _ => None,
        })
        .collect();
    assert_eq!(
        dispatches,
        vec![0, 1],
        "a closed generation is never recreated; the next attempt opens generation 1 in its \
         own slot"
    );
}

fn recorded_spend(fixture: &Fixture) -> f64 {
    crate::engine::topology::select::Spend::replay(
        &TopologyFold::parse_log(&fixture.log_bytes()).expect("the planted log parses"),
    )
    .run_usd()
}

fn step_until_budget_stop(
    run: &mut crate::engine::topology::run::TopologyRun,
    seams: &crate::engine::topology::run::RunSeams<'_>,
    hooks: &mut dyn TopologyHooks,
) -> Vec<String> {
    let mut shapes = Vec::new();
    for _ in 0..6 {
        let step = run.step(seams, hooks);
        shapes.push(progress_shape(&step));
        if matches!(step, Ok(Progress::BudgetExceeded)) {
            return shapes;
        }
    }
    panic!("no budget stop within six steps: {shapes:?}");
}

pub(super) fn run_a_fault_between_the_closure_close_and_its_scrub_is_reclaimed_by_the_next_resume()
{
    use crate::engine::topology::select::Ceiling;
    use crate::topology::fold::GenerationClass;

    let fixture = Fixture::two_tasks("closure-prefix-fault");
    publish_alpha(&fixture);
    let shared = harness();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::erroring();
    let manager = fixture.manager();
    let slot = crate::engine::topology::dispatch::task_slot(BETA, GEN);
    let worktree = manager.slot_path(&slot);
    let refs_before = candidates_refs_of(&fixture);
    assert_eq!(
        refs_before.len(),
        1,
        "alpha's candidates ref stands before the closure: {refs_before:?}"
    );
    let mut armed = ArmedFinalization::answering_at_nth(
        &shared,
        (
            EffectSiteId::Worktree(WorktreeSite::Remove),
            HookPhase::Before,
        ),
        Injection::Error,
        2,
    );
    let error = with_live_run_hooked(
        &fixture,
        &mut armed,
        Ceiling {
            run_usd: Some(recorded_spend(&fixture) + 0.01),
            task_usd: None,
        },
        &adapters,
        |run, seams, hooks| {
            let shapes = step_until_budget_stop(run, seams, hooks);
            assert_eq!(
                shapes,
                vec!["settled(k1, false)", "BudgetExceeded"],
                "alpha's recorded cost and beta's one attempt meet the ceiling"
            );
            assert!(
                matches!(
                    run.fold()
                        .task(BETA)
                        .and_then(|task| task.generations.first())
                        .map(|generation| &generation.class),
                    Some(GenerationClass::RetainedIdle { .. })
                ),
                "beta's session is retained at the stop: {shapes:?}"
            );
            run.step(seams, hooks)
                .expect_err("the scrub after the close is refused, and the command ends")
        },
    );
    assert!(
        message(&error).contains("Worktree.Remove") || message(&error).contains("injected"),
        "{}",
        message(&error)
    );
    assert_eq!(
        shared.lock().unwrap_or_else(PoisonError::into_inner).count(
            EffectSiteId::Worktree(WorktreeSite::Remove),
            HookPhase::Before
        ),
        2,
        "the resume's scrub of alpha's closed generation came first; the closure's scrub of \
         beta's is the one faulted"
    );
    let log = TopologyFold::parse_log(&fixture.log_bytes()).expect("the log parses");
    let closed = closed_generations(&log);
    assert_eq!(
        closed.len(),
        1,
        "one close for the retained generation: {closed:?}"
    );
    assert_eq!((closed[0].key, closed[0].generation), (BETA, GEN));
    assert!(
        finished_events(&log).is_empty(),
        "the fault stopped closure before `run_finished`"
    );
    assert!(
        worktree.exists() && manager.intents().expect("intents").contains(&slot),
        "the fault came before the removal: the worktree and intent stand"
    );
    assert_eq!(
        log.iter()
            .filter(|event| matches!(event.body, TopologyEventBody::BudgetExceeded { .. }))
            .count(),
        1
    );

    let (recovered, handle) =
        resume_with_real_refs(&fixture, &harness()).expect("the interrupted closure resumes");
    assert!(
        !worktree.exists() && !manager.intents().expect("intents").contains(&slot),
        "the resume reclaims the closed generation's worktree and intent"
    );
    assert_eq!(
        candidates_refs_of(&fixture),
        refs_before,
        "every candidates ref is kept"
    );
    assert!(
        recovered.resumed.budget_stop_cleared,
        "the epoch's stop is cleared"
    );
    assert!(handle.fold.budget_stop().is_none() && handle.fold.finished().is_none());
    assert_eq!(
        closed_generations(&TopologyFold::parse_log(&fixture.log_bytes()).expect("parses")).len(),
        1,
        "the resume closes nothing again"
    );
    let seams = DriveSeams {
        run_ceiling_usd: Some(0.2),
        ..DriveSeams::default()
    };
    let runner = driven_runner(&seams);
    let mut hooks = HarnessTopologyHooks::new(harness());
    let driven = drive_handle(&fixture, handle, &seams, 1, &runner, &mut hooks);
    assert!(
        matches!(driven.progress.first(), Some(Ok(Progress::BudgetExceeded))),
        "the ceiling is met again in the new epoch: {:?}",
        driven.progress
    );
    let log = TopologyFold::parse_log(&fixture.log_bytes()).expect("the log parses");
    let mut resumes = 0u32;
    let mut stops: Vec<(u32, u32)> = Vec::new();
    for event in &log {
        match &event.body {
            TopologyEventBody::RunResumed { .. } => resumes += 1,
            TopologyEventBody::BudgetExceeded { data } => stops.push((data.epoch.0, resumes)),
            _ => {}
        }
    }
    assert_eq!(
        stops,
        vec![(1, 1), (2, 2)],
        "a budget stop per epoch as (epoch, resumes before it)"
    );
}

pub(super) fn run_an_append_error_at_the_run_ending_close_ends_the_command_and_the_next_resume_closes_the_generation()
 {
    use crate::engine::topology::select::Ceiling;
    use crate::topology::events::GenerationCloseReason;
    use crate::topology::fold::GenerationClass;

    for (point, durable, fail_barrier) in [
        (SubEffectPoint::Written, false, false),
        (SubEffectPoint::WrittenFull, true, false),
        (SubEffectPoint::WrittenFull, true, true),
    ] {
        let tag = format!(
            "close-append-{point}{}",
            if fail_barrier { "-barrier-fails" } else { "" }
        );
        let fixture = Fixture::two_tasks(&tag);
        publish_alpha(&fixture);
        let shared = harness();
        let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::erroring();
        let manager = fixture.manager();
        let slot = crate::engine::topology::dispatch::task_slot(BETA, GEN);
        let worktree = manager.slot_path(&slot);
        let refs_before = candidates_refs_of(&fixture);
        assert_eq!(refs_before.len(), 1, "{tag}: alpha's candidates ref stands");
        let untouched_after = [
            EffectSiteId::Worktree(WorktreeSite::Remove),
            EffectSiteId::Worktree(WorktreeSite::RemoveIntent),
            EffectSiteId::RunDir(RunDirSite::WriteReport),
        ];
        let (error, poisoned, counts_before) = with_live_run(
            &fixture,
            &shared,
            Ceiling {
                run_usd: Some(recorded_spend(&fixture) + 0.01),
                task_usd: None,
            },
            &adapters,
            |run, seams, hooks| {
                let shapes = step_until_budget_stop(run, seams, hooks);
                assert_eq!(
                    shapes,
                    vec!["settled(k1, false)", "BudgetExceeded"],
                    "{tag}: alpha's recorded cost and beta's one attempt meet the ceiling"
                );
                assert!(
                    matches!(
                        run.fold()
                            .task(BETA)
                            .and_then(|task| task.generations.first())
                            .map(|generation| &generation.class),
                        Some(GenerationClass::RetainedIdle { .. })
                    ),
                    "{tag}: beta's session is retained at the stop: {shapes:?}"
                );
                let counts_before: Vec<u32> = {
                    let mut seen = shared.lock().unwrap_or_else(PoisonError::into_inner);
                    seen.arm(
                        EffectSiteId::Event(EventSite::Append),
                        point,
                        InjectionMode::ErrorReturn,
                    )
                    .expect("the point supports an error return");
                    if fail_barrier {
                        seen.arm(
                            EffectSiteId::Event(EventSite::OpenLog),
                            SubEffectPoint::SyncPrefix,
                            InjectionMode::ErrorReturn,
                        )
                        .expect("the barrier supports an error return");
                    }
                    untouched_after
                        .iter()
                        .map(|site| seen.count(*site, HookPhase::Before))
                        .collect()
                };
                let error = run
                    .step(seams, hooks)
                    .expect_err("the generation_closed append errors and ends the command");
                (error, run.fold().is_poisoned(), counts_before)
            },
        );
        let text = message(&error);
        assert!(
            text.contains("generation_closed"),
            "{tag}: the protocol names the event kind: {text}"
        );
        assert_eq!(
            text.contains("undetermined"),
            fail_barrier,
            "{tag}: the outcome is undetermined exactly when the replacement barrier failed \
             after the whole line was written, and asserted otherwise: {text}"
        );
        assert!(poisoned, "{tag}: the fold is poisoned");
        assert!(
            worktree.exists() && manager.intents().expect("intents").contains(&slot),
            "{tag}: the error came before the scrub: the worktree and intent stand"
        );
        {
            let seen = shared.lock().unwrap_or_else(PoisonError::into_inner);
            for (site, before) in untouched_after.iter().zip(counts_before) {
                assert_eq!(
                    seen.count(*site, HookPhase::Before),
                    before,
                    "{tag}: `{site}` ran after the append error"
                );
            }
        }
        assert!(
            !fixture.public().join("report.json").exists(),
            "{tag}: no report was derived from the poisoned fold"
        );
        let log =
            TopologyFold::parse_log(&fixture.log_bytes()).expect("the reader drops a torn tail");
        assert_eq!(
            closed_generations(&log).len(),
            usize::from(durable),
            "{tag}: the close is durable exactly when the whole line was written"
        );
        assert!(finished_events(&log).is_empty(), "{tag}");

        let (recovered, handle) =
            resume_with_real_refs(&fixture, &harness()).expect("the interrupted closure resumes");
        assert_log_replays_twice_equal(&fixture, Some(&handle.fold), &tag);
        assert!(
            !worktree.exists() && !manager.intents().expect("intents").contains(&slot),
            "{tag}: the resume reclaims the closed generation's worktree and intent"
        );
        assert_eq!(
            candidates_refs_of(&fixture),
            refs_before,
            "{tag}: every candidates ref is kept"
        );
        assert!(
            recovered.resumed.budget_stop_cleared,
            "{tag}: the epoch's stop is cleared"
        );
        assert!(handle.fold.budget_stop().is_none() && handle.fold.finished().is_none());
        let closed = closed_generations(
            &TopologyFold::parse_log(&fixture.log_bytes()).expect("the log parses"),
        );
        assert_eq!(
            closed.len(),
            1,
            "{tag}: one close for beta's generation: {closed:?}"
        );
        assert_eq!((closed[0].key, closed[0].generation), (BETA, GEN), "{tag}");
        let expected = if durable {
            GenerationCloseReason::RunEnding {
                outcome: RunOutcome::BudgetExceeded,
            }
        } else {
            GenerationCloseReason::ResumeDiscardsRetainedSession
        };
        assert_eq!(
            closed[0].reason, expected,
            "{tag}: a durable close is the closure's own; a torn one is redone by the resume"
        );
    }
}
