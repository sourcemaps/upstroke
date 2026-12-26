#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;

struct ArmedHooks {
    inner: HarnessTopologyHooks,
    rundir: ArmedRunDir,
}

struct ArmedRunDir {
    harness: Arc<Mutex<HookHarness>>,
    site: RunDirSite,
    phase: HookPhase,
    nth: usize,
    seen: usize,
}

impl ArmedHooks {
    fn new(
        harness: &Arc<Mutex<HookHarness>>,
        (site, phase, nth): (RunDirSite, HookPhase, usize),
    ) -> Self {
        Self {
            inner: HarnessTopologyHooks::new(Arc::clone(harness)),
            rundir: ArmedRunDir {
                harness: Arc::clone(harness),
                site,
                phase,
                nth,
                seen: 0,
            },
        }
    }
}

impl rundir::RunDirHooks for ArmedRunDir {
    fn hook(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        self.harness
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .hook(site, phase);
        if site != EffectSiteId::RunDir(self.site) || phase != self.phase {
            return Injection::Proceed;
        }
        self.seen += 1;
        if self.seen == self.nth {
            Injection::Error
        } else {
            Injection::Proceed
        }
    }
}

impl TopologyHooks for ArmedHooks {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        self.inner.effects()
    }

    fn rundir(&mut self) -> &mut dyn rundir::RunDirHooks {
        &mut self.rundir
    }

    fn events(&mut self) -> &mut dyn crate::events::log::EventHooks {
        self.inner.events()
    }

    fn container(&mut self) -> &mut dyn crate::runner::container::ContainerHooks {
        self.inner.container()
    }

    fn spawn(&mut self) -> &mut dyn crate::agent::proc::SpawnHooks {
        self.inner.spawn()
    }
}

pub(super) fn resume_finalizes_halted_then_refuses() {
    for (tag, outcome) in [
        ("halted", RunOutcome::Halted),
        ("complete", RunOutcome::Complete),
    ] {
        let planted = with_a_candidate_pin_no_crash_leaves(plant_finished_run(
            &format!("finished-{tag}"),
            outcome.clone(),
        ));
        let fixture = &planted.fixture;
        let manager = fixture.manager();
        assert!(
            planted.beta_worktree.exists()
                && manager
                    .intents()
                    .expect("intents")
                    .contains(&planted.beta_slot),
            "the closed generation's worktree and intent are what step (i) prunes ({tag})"
        );
        assert_eq!(
            ref_target(fixture, planted.candidate.candidate_ref.as_str()).as_deref(),
            Some(planted.candidate.commit_sha.as_str()),
            "the candidates ref is there before finalization ({tag})"
        );
        assert!(
            ref_target(fixture, planted.prepared_pin.as_str()).is_some(),
            "and so is the candidate-prepared pin ({tag})"
        );
        let harness = harness();
        let runtime = runtime_holding_the_record();
        let certifies = AlwaysCertifies;
        let given = Given::healthy(fixture, &runtime, &certifies);

        let orphan = manager
            .execution_root()
            .join("intents")
            .join(format!(".stage-task-{}.tmp", crate::ulid::ulid()));
        crate::workspace_manager::fixture::write_file(&orphan, b"{\"half\":");
        let torn_slot = crate::engine::topology::dispatch::task_slot(
            crate::topology::registry::TaskKey(9),
            GEN,
        );
        manager
            .write_intent(&mut crate::workspace_manager::NoHooks, &torn_slot)
            .expect("the torn add's intent, durable before the add");
        let torn_path = manager.slot_path(&torn_slot);
        let torn_admin = manager.common_git_dir().join("worktrees").join(
            torn_path
                .file_name()
                .expect("a slot path has a final component"),
        );
        crate::workspace_manager::fixture::write_file(
            &torn_admin.join("locked"),
            b"initializing\n",
        );
        crate::workspace_manager::fixture::write_file(&torn_admin.join("gitdir"), b"");
        crate::workspace_manager::fixture::create_dir(&torn_path);
        let torn_before = (
            std::fs::read(torn_admin.join("locked")).expect("the torn lock"),
            std::fs::read(torn_admin.join("gitdir")).expect("the torn gitdir"),
        );
        let before = fixture.log_bytes();
        let (result, _) = resume(fixture, &harness, &given);

        let text = message(&result.expect_err("a finished run does not continue"));
        assert!(
            text.contains("already finished as"),
            "the refusal says the run is over ({tag}): {text}"
        );
        assert!(
            text.contains("finalized"),
            "and that step (b) finalized it before refusing ({tag}): {text}"
        );
        assert!(
            text.contains(match outcome {
                RunOutcome::Halted => "halted",
                _ => "complete",
            }),
            "and names the outcome ({tag}): {text}"
        );
        assert!(
            !orphan.exists(),
            "the staging orphan is reclaimed by finalization, which holds the ownership proof \
             reclaim lacks ({tag})"
        );
        assert!(
            text.contains("passed over and left as found")
                && text.contains(&torn_admin.display().to_string()),
            "the refusal names the registration finalization could not bind ({tag}): {text}"
        );
        assert!(
            !torn_path.exists(),
            "the torn add's contained checkout is reclaimed under the finalizer's proof ({tag})"
        );
        assert_eq!(
            (
                std::fs::read(torn_admin.join("locked")).expect("the torn lock stands"),
                std::fs::read(torn_admin.join("gitdir")).expect("the torn gitdir stands"),
            ),
            torn_before,
            "the registration nothing binds is left byte-identical ({tag})"
        );
        assert_eq!(
            fixture.log_bytes(),
            before,
            "finalization appends nothing: the log is byte-identical ({tag})"
        );

        let report = report_of(fixture);
        assert_eq!(report.outcome, Some(outcome.clone()), "{tag}");
        assert_eq!(
            report.runner, fixture.started.runner,
            "the report names the run's runner: kind, policy, image reference, id and digest \
             from `run_started` ({tag})"
        );
        assert_eq!(report.run_id, RUN_ID);
        {
            let seen = harness.lock().unwrap_or_else(PoisonError::into_inner);
            assert_eq!(
                seen.count(
                    EffectSiteId::RunDir(RunDirSite::WriteReport),
                    HookPhase::After
                ),
                1,
                "`RunDir.WriteReport` ran once ({tag})"
            );
            assert!(
                seen.touched(EffectSiteId::Worktree(WorktreeSite::RemoveExecutionRoot)),
                "step (vi) ran ({tag})"
            );
        }

        assert!(
            !planted.beta_worktree.exists(),
            "step (i) prunes the closed generation's worktree ({tag})"
        );
        assert!(
            !manager
                .intents()
                .expect("intents")
                .contains(&planted.beta_slot),
            "and its intent ({tag})"
        );
        assert!(
            ref_target(fixture, planted.prepared_pin.as_str()).is_none(),
            "step (iv) prunes the candidate-prepared pin ({tag})"
        );
        match outcome {
            RunOutcome::Halted => {
                assert_eq!(
                    ref_target(fixture, planted.candidate.candidate_ref.as_str()).as_deref(),
                    Some(planted.candidate.commit_sha.as_str()),
                    "Halted retains the candidates ref as forensic output (R11)"
                );
                assert_eq!(
                    report
                        .retained_candidates
                        .iter()
                        .map(|retained| (
                            retained.key,
                            retained.generation,
                            retained.candidates_ref.as_str(),
                            retained.commit_sha.as_str(),
                        ))
                        .collect::<Vec<_>>(),
                    vec![(
                        ALPHA.0,
                        GEN.0,
                        planted.candidate.candidate_ref.as_str(),
                        planted.candidate.commit_sha.as_str(),
                    )],
                    "and the report lists it with its SHA"
                );
            }
            _ => {
                assert_eq!(
                    ref_target(fixture, planted.candidate.candidate_ref.as_str()),
                    None,
                    "Complete prunes the candidates ref (step (v))"
                );
                assert!(
                    report.retained_candidates.is_empty(),
                    "and the report, written before the pruning, already describes the pruned \
                     state: {:?}",
                    report.retained_candidates
                );
            }
        }
        assert!(
            !manager.execution_root().exists(),
            "step (vi) removes the emptied execution root (R18) ({tag})"
        );
        assert!(
            manager
                .refs_under(&crate::engine::topology::candidate::run_namespace(RUN_ID))
                .expect("refs")
                .iter()
                .all(|(refname, _)| !refname.contains("/candidate-prepared/")),
            "no candidate-prepared pin survives finalization ({tag})"
        );

        let report_bytes = std::fs::read(fixture.public().join("report.json")).expect("report");
        let (again, _) = resume(fixture, &harness, &given);
        let text = message(&again.expect_err("a finalized run refuses again"));
        assert!(
            text.contains("already finished as") && text.contains("already current"),
            "the second resume finds the report current and refuses ({tag}): {text}"
        );
        assert_eq!(
            std::fs::read(fixture.public().join("report.json")).expect("report"),
            report_bytes,
            "the report is regenerated only when missing or stale ({tag})"
        );
        assert_eq!(
            harness
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .count(
                    EffectSiteId::RunDir(RunDirSite::WriteReport),
                    HookPhase::After
                ),
            2,
            "and the second resume consulted the report's sites again — the fresh branch's \
             directory barrier runs through them since round 5 — and wrote nothing: the bytes \
             above are byte-identical ({tag})"
        );
        assert_eq!(
            fixture.log_bytes(),
            before,
            "still nothing appended ({tag})"
        );
    }
}

pub(super) fn resume_reclaims_a_provable_husk_beside_the_run_and_retains_a_possibly_committed_one()
{
    const RECLAIMED: &str = "01KZTHUSK00000000000000002";
    const RETAINED: &str = "01KZTKEEP00000000000000003";

    let fixture = Fixture::healthy("husk-beside");
    let harness = harness();
    let runtime = runtime_holding_the_record();

    let reclaimed = plant_husk(&fixture, RECLAIMED, false);
    let retained = plant_husk(&fixture, RETAINED, true);
    let retained_before = tree_bytes(&retained.private);
    assert!(
        !retained_before.is_empty(),
        "the retained husk must have a private half, or its comparison proves nothing"
    );

    let censused = chain_to_census(
        &fixture,
        &harness,
        &runtime,
        &IncarnationId(RESUMER.to_owned()),
    )
    .expect("the census completes");
    let report = censused.run_dirs();

    assert_eq!(
        report
            .of(RECLAIMED)
            .expect("the provable husk is censused")
            .outcome,
        RunDirOutcome::ReclaimedBothHalves,
        "a resume reclaims under the ownership proof; it does not merely report"
    );
    assert!(!reclaimed.private.exists(), "the private half is gone");
    assert!(!reclaimed.public.exists(), "and so is the public directory");

    let private_at = first_observation(
        &harness,
        EffectSiteId::RunDir(RunDirSite::RemovePrivateHusk),
    )
    .expect("the private half went through the proof-token funnel");
    let public_at = first_observation(&harness, EffectSiteId::RunDir(RunDirSite::RemovePublicHusk))
        .expect("and the public directory through its own");
    assert!(
        private_at < public_at,
        "the private half first ({private_at}), the public directory with the marker last \
         ({public_at})"
    );

    assert_eq!(
        report
            .of(RETAINED)
            .expect("the retained husk is censused")
            .outcome,
        RunDirOutcome::Retained(RetainReason::PossiblyCommitted),
    );
    assert_eq!(
        tree_bytes(&retained.private),
        retained_before,
        "nothing private that carries a commit record is deleted by any census"
    );
    assert!(retained.public.exists(), "nor is its public half");

    assert_eq!(
        report
            .of(RUN_ID)
            .expect("the resuming run is censused too")
            .outcome,
        RunDirOutcome::RepairedStaleMarker,
    );
    assert!(!fixture.public().join(rundir::MARKER).exists());
    assert!(fixture.log().exists(), "and the run itself is untouched");
}

pub(super) fn resume_completes_past_a_husk_whose_private_half_cannot_be_removed() {
    const STUCK: &str = "01AAAASTUCK000000000000000";
    assert!(STUCK < RUN_ID, "the husk must sort before this run's id");

    let fixture = Fixture::healthy("husk-unreclaimable");
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);

    let stuck = plant_husk(&fixture, STUCK, false);
    let before = tree_bytes(&stuck.private);
    assert!(
        !before.is_empty(),
        "the husk must have a private half, or its comparison proves nothing"
    );
    assert!(
        fixture.public().join(rundir::MARKER).exists(),
        "this run's own stale marker must be there, or the second claim is vacuous"
    );

    let mut hooks = ArmedHooks::new(
        &harness,
        (RunDirSite::RemovePrivateHusk, HookPhase::Before, 1),
    );
    let (outcome, _) = resume_with(&fixture, &mut hooks, &given);

    let (_, handle) = outcome.expect("a husk beside the run cannot end the resume");

    assert!(stuck.public.exists(), "the public half was removed anyway");
    assert!(
        stuck.public.join(rundir::MARKER).exists(),
        "`.creating` is the private half's only locator and it is gone"
    );
    assert_eq!(
        tree_bytes(&stuck.private),
        before,
        "the arming is `Before`, so the removal never ran"
    );

    assert!(
        !fixture.public().join(rundir::MARKER).exists(),
        "the own-run stale-marker repair was skipped because a husk sorting \
         earlier could not be reclaimed"
    );
    let seen = harness.lock().unwrap_or_else(PoisonError::into_inner);
    assert!(
        seen.touched(EffectSiteId::RunDir(RunDirSite::RemoveMarker)),
        "recovery step (a1)'s own repair never reached its funnel"
    );
    assert!(
        !seen.touched(EffectSiteId::RunDir(RunDirSite::RemovePublicHusk)),
        "the public half was removed after the private removal refused, which \
         orphans the private half permanently"
    );
    assert_log_replays_twice_equal(&fixture, Some(&handle.fold), "after the resume");
}

pub(super) fn the_resume_census_reports_the_husk_it_could_not_reclaim() {
    const STUCK: &str = "01AAAASTUCK000000000000000";

    let fixture = Fixture::healthy("husk-unreclaimable-report");
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let stuck = plant_husk(&fixture, STUCK, false);

    let mut hooks = ArmedHooks::new(
        &harness,
        (RunDirSite::RemovePrivateHusk, HookPhase::Before, 1),
    );
    let censused = chain_to_census_with(
        &fixture,
        &mut hooks,
        &runtime,
        &IncarnationId(RESUMER.to_owned()),
    )
    .expect("the census completes over a husk it could not reclaim");
    let report = censused.run_dirs();

    let entry = report.of(STUCK).expect("the husk is still an entry");
    let RunDirOutcome::Unreclaimable { step, detail } = &entry.outcome else {
        panic!("the failure is not an outcome: {:?}", entry.outcome);
    };
    assert_eq!(*step, FailedStep::PrivateHalf);
    assert!(!detail.is_empty(), "the error was dropped");
    assert!(
        !entry.outcome.deleted_a_private_half(),
        "a removal that returned an error claims the half is gone"
    );
    assert!(
        entry.outcome.may_have_deleted_a_private_half(),
        "a removal that may have emptied the tree reports it untouched"
    );
    assert_eq!(
        entry.locator.as_deref(),
        Some(stuck.private.as_path()),
        "retained and reported **with its locator**"
    );
    assert_eq!(report.unreclaimable().len(), 1);

    assert_eq!(
        report
            .of(RUN_ID)
            .expect("the resuming run is censused too")
            .outcome,
        RunDirOutcome::RepairedStaleMarker,
    );
}

pub(super) fn resume_refused_while_reaper_hold_observed_then_succeeds() {
    let fixture = Fixture::healthy("reaper-hold");

    #[cfg(unix)]
    {
        let cleanup = fixture.public().join("cleanup.lock");
        mkdir(&cleanup);
        let harness = harness();
        let runtime = runtime_holding_the_record();
        let certifies = AlwaysCertifies;
        let given = Given::healthy(&fixture, &runtime, &certifies);
        let started = crate::util::test_ambient::instant_now();
        let (result, _) = resume(&fixture, &harness, &given);
        let refused_after = started.elapsed();
        let text = message(&result.expect_err("a surviving reaper hold refuses"));
        assert!(
            text.contains("still has a process of its own alive"),
            "the refusal names the hold it observed: {text}"
        );
        assert!(
            refused_after < Duration::from_secs(5),
            "a first resume never waits for a hold it observes: refused after {refused_after:?}"
        );
        assert!(
            harness
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .observed(
                    EffectSiteId::Lock(LockSite::ObserveCleanupHold),
                    HookPhase::Before
                ),
            "R28 is observed, never owned — and the site says so"
        );
        rundir::remove_public_husk(&cleanup, &mut NoHooks).expect("the reaper released its hold");
    }

    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let (result, _) = resume_holding(&fixture, &harness, &given);
    let (_, handle) = result.expect("with no hold observed, the resume proceeds");
    let seen = harness.lock().unwrap_or_else(PoisonError::into_inner);
    assert!(
        seen.observed(
            EffectSiteId::Lock(LockSite::ObserveCleanupHold),
            HookPhase::Before
        ),
        "the hold is observed on every resume, not only when one is held"
    );
    assert!(
        seen.observed(
            EffectSiteId::Lock(LockSite::AcquireWorktree),
            HookPhase::Before
        ) && seen.observed(EffectSiteId::Lock(LockSite::AcquireRun), HookPhase::Before),
        "and both R17 holds were taken"
    );
    assert!(
        seen.observed(
            EffectSiteId::Lock(LockSite::ProbeCleanupExclusive),
            HookPhase::Before
        ) && seen.observed(
            EffectSiteId::Lock(LockSite::ProbeCleanupExclusive),
            HookPhase::After
        ),
        "and the run lock's exclusive cleanup probe was taken and given back"
    );
    assert_log_replays_twice_equal(&fixture, Some(&handle.fold), "after the resume");
}
