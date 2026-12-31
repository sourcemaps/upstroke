#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

/// The root's removal is finalization's last step on the run's worktrees, so the
/// registrations its walks deleted are made durable there, inside the site and
/// before anything of the root goes.
#[test]
fn finalization_syncs_the_common_git_directory_within_the_execution_roots_removal() {
    let planted = plant_finished_run_with(
        "finalize-root-barrier",
        RunOutcome::Complete,
        AlphaEnd::Published,
        FinishedResidue {
            snapshot: true,
            staging: true,
            prepared_pin: true,
        },
    );
    let fixture = &planted.fixture;
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(fixture, &runtime, &certifies);
    let harness = harness();
    let mut hooks = BarrierHooks::armed(
        &harness,
        (EffectSiteId::Lock(LockSite::Release), HookPhase::After),
        Injection::Proceed,
    );
    let (result, _) = resume_with(fixture, &mut hooks, &given);
    let text = message(&result.expect_err("the resume finalizes then refuses"));
    assert!(
        text.contains("already finished as") && text.contains("finalized"),
        "{text}"
    );

    let timeline = hooks.timeline();
    let synced_by = |phase: HookPhase| {
        let site = EffectSiteId::Worktree(WorktreeSite::RemoveExecutionRoot);
        timeline
            .iter()
            .find(|seen| seen.site == site && seen.phase == phase)
            .map(|seen| seen.synced_dirs.as_slice())
            .unwrap_or_else(|| panic!("`{site}`/{phase} was not reached: {timeline:?}"))
    };
    let taken = &synced_by(HookPhase::After)[synced_by(HookPhase::Before).len()..];
    let manager = fixture.manager();
    assert!(
        taken
            .iter()
            .any(|synced| synced.as_path() == manager.common_git_dir()),
        "between the site's two phases: {taken:?}"
    );
    assert_finalized(&planted, &RunOutcome::Complete, "after the barriers");
}

pub(in super::super) fn candidates_refs_of(fixture: &Fixture) -> Vec<(String, String)> {
    let mut refs: Vec<(String, String)> = fixture
        .manager()
        .refs_under(&format!(
            "{}candidates/",
            crate::engine::topology::candidate::run_namespace(RUN_ID)
        ))
        .expect("refs");
    refs.sort();
    refs
}

pub(in super::super) fn pins_of(fixture: &Fixture) -> Vec<String> {
    let namespace = crate::engine::topology::candidate::run_namespace(RUN_ID);
    fixture
        .manager()
        .refs_under(&namespace)
        .expect("refs")
        .into_iter()
        .map(|(refname, _)| refname)
        .filter(|refname| {
            refname.contains("/prepared/") || refname.contains("/candidate-prepared/")
        })
        .collect()
}

#[track_caller]
pub(in super::super) fn assert_finalized(
    planted: &FinishedPlanting,
    outcome: &RunOutcome,
    tag: &str,
) {
    let fixture = &planted.fixture;
    let manager = fixture.manager();
    assert!(
        !planted.beta_worktree.exists(),
        "{tag}: (i) the closed generation's worktree is pruned"
    );
    assert!(
        manager.intents().expect("intents").is_empty(),
        "{tag}: every intent — task, snapshot, staging — is pruned: {:?}",
        manager.intents().expect("intents")
    );
    if let Some(snapshot) = &planted.snapshot {
        assert!(!snapshot.exists(), "{tag}: (ii) the snapshot is pruned");
    }
    if let Some(staging) = &planted.staging {
        assert!(
            !staging.exists(),
            "{tag}: (iii) the staging worktree is pruned"
        );
    }
    assert!(
        pins_of(fixture).is_empty(),
        "{tag}: (iv) every prepared and candidate-prepared pin is pruned: {:?}",
        pins_of(fixture)
    );
    let refs = candidates_refs_of(fixture);
    match outcome {
        RunOutcome::Complete => assert!(
            refs.is_empty(),
            "{tag}: (v) Complete prunes every candidates ref: {refs:?}"
        ),
        _ => assert_eq!(
            refs,
            vec![(
                planted.candidate.candidate_ref.as_str().to_owned(),
                planted.candidate.commit_sha.as_str().to_owned()
            )],
            "{tag}: (v) every other outcome retains the candidates refs"
        ),
    }
    assert!(
        !manager.execution_root().exists(),
        "{tag}: (vi) the emptied execution root is pruned"
    );
    planted.answer_files.assert_untouched(tag);
    let report = report_of(fixture);
    assert_eq!(report.outcome.as_ref(), Some(outcome), "{tag}");
    assert_eq!(
        report.retained_candidates.len(),
        usize::from(*outcome != RunOutcome::Complete),
        "{tag}: the report lists the retained refs and nothing at Complete"
    );
    assert_eq!(
        finished_events(&TopologyFold::parse_log(&fixture.log_bytes()).expect("parses")).len(),
        1,
        "{tag}: finalization appends nothing"
    );
    assert!(
        !planted.report_leftover.exists()
            && rundir::report_staging_leftovers(&fixture.public(), &fixture.private())
                .expect("listed")
                .is_empty(),
        "{tag}: the staged report a dead writer left is reclaimed inside the report site, on \
         either branch, and nothing of the report's protocol is left staged"
    );
    assert_objects_kept(planted, tag);
}

pub(in super::super) fn finalization_effects(outcome: &RunOutcome) -> Vec<FinalizationEffect> {
    use crate::topology::effects::{LockSite, SnapshotSite};
    fn has_slot(
        planted: &FinishedPlanting,
        is: fn(&crate::workspace_manager::Slot) -> bool,
    ) -> bool {
        planted
            .fixture
            .manager()
            .intents()
            .expect("intents")
            .iter()
            .any(is)
    }
    fn ref_present(planted: &FinishedPlanting, refname: &str) -> bool {
        ref_target(&planted.fixture, refname).is_some()
    }
    let mut effects = vec![
        FinalizationEffect {
            sites: vec![
                EffectSiteId::RunDir(RunDirSite::WriteReport),
                EffectSiteId::Report(crate::topology::effects::ReportSite::Write),
            ],
            label: "report written",
            done: |planted| {
                planted.fixture.public().join("report.json").is_file()
                    && !planted.report_leftover.exists()
            },
            planted: |_| true,
        },
        FinalizationEffect {
            sites: vec![EffectSiteId::Worktree(WorktreeSite::Remove)],
            label: "beta's worktree removed",
            done: |planted| !planted.beta_worktree.exists(),
            planted: |_| true,
        },
        FinalizationEffect {
            sites: vec![EffectSiteId::Worktree(WorktreeSite::RemoveIntent)],
            label: "beta's intent removed",
            done: |planted| {
                !has_slot(planted, |slot| {
                    matches!(slot, crate::workspace_manager::Slot::Task { .. })
                })
            },
            planted: |_| true,
        },
        FinalizationEffect {
            sites: vec![EffectSiteId::Snapshot(SnapshotSite::Remove)],
            label: "the snapshot removed",
            done: |planted| planted.snapshot.as_ref().is_some_and(|path| !path.exists()),
            planted: |_| true,
        },
        FinalizationEffect {
            sites: vec![EffectSiteId::Snapshot(SnapshotSite::RemoveIntent)],
            label: "the snapshot's intent removed",
            done: |planted| {
                !has_slot(planted, |slot| {
                    matches!(slot, crate::workspace_manager::Slot::Snapshot { .. })
                })
            },
            planted: |_| true,
        },
        FinalizationEffect {
            sites: vec![EffectSiteId::Worktree(WorktreeSite::RemoveStaging)],
            label: "the staging worktree removed",
            done: |planted| planted.staging.as_ref().is_some_and(|path| !path.exists()),
            planted: |_| true,
        },
        FinalizationEffect {
            sites: vec![EffectSiteId::Worktree(WorktreeSite::RemoveStagingIntent)],
            label: "the staging intent removed",
            done: |planted| {
                !has_slot(planted, |slot| {
                    matches!(slot, crate::workspace_manager::Slot::Staging { .. })
                })
            },
            planted: |_| true,
        },
        FinalizationEffect {
            sites: vec![EffectSiteId::Ref(RefSite::DeletePreparedPin)],
            label: "the prepared pin deleted",
            done: |planted| {
                planted
                    .proposal_pin
                    .as_ref()
                    .is_some_and(|pin| !ref_present(planted, pin.as_str()))
            },
            planted: |_| true,
        },
        FinalizationEffect {
            sites: vec![EffectSiteId::Ref(RefSite::DeleteCandidatePin)],
            label: "the candidate-prepared pin deleted",
            done: |planted| !ref_present(planted, planted.prepared_pin.as_str()),
            planted: |planted| planted.surplus_candidate_pin,
        },
    ];
    if *outcome == RunOutcome::Complete {
        effects.push(FinalizationEffect {
            sites: vec![EffectSiteId::Ref(RefSite::DeleteCandidatesRef)],
            label: "the candidates ref deleted",
            done: |planted| candidates_refs_of(&planted.fixture).is_empty(),
            planted: |_| true,
        });
    }
    effects.push(FinalizationEffect {
        sites: vec![EffectSiteId::Worktree(WorktreeSite::RemoveExecutionRoot)],
        label: "the execution root removed",
        done: |planted| !planted.fixture.manager().execution_root().exists(),
        planted: |_| true,
    });
    effects.push(FinalizationEffect {
        sites: vec![EffectSiteId::Lock(LockSite::Release)],
        label: "the run lock released",
        done: |planted| !rundir::is_running(&planted.fixture.public()),
        planted: |_| true,
    });
    effects
}

#[track_caller]
pub(in super::super) fn assert_objects_kept(planted: &FinishedPlanting, tag: &str) {
    let fixture = &planted.fixture;
    let (fold, _) = replayed_with_events(fixture);
    let inventory = ledger_inventory(fixture, &fold, &planted.released, &planted.store);
    let store = store_objects(&fixture.repo_root);
    let missing: Vec<&String> = planted
        .store
        .iter()
        .filter(|object| store.binary_search(object).is_err())
        .collect();
    assert_eq!(
        (
            inventory.released_objects_missing,
            inventory.store_objects_missing
        ),
        (0, 0),
        "{tag}: R27 — finalization deleted an object the run's refs and worktrees referenced \
         ({} checked) or one the store held before it ({} listed; missing {missing:?}, the \
         planted orphan being {})",
        inventory.released_objects_checked,
        inventory.store_objects,
        planted.orphan
    );
    assert!(
        fixture
            .manager()
            .object_exists(&planted.orphan)
            .expect("cat-file"),
        "{tag}: R27 — the already-unreachable object the run never made is still in the store"
    );
    assert!(
        crate::workspace_manager::unreachable_objects(&fixture.repo_root)
            .expect("fsck")
            .contains(&planted.orphan),
        "{tag}: and still unreachable: finalization neither pruned nor referenced it"
    );
}

pub(in super::super) fn fault_at_a_finalization_cell_and_converge(
    planted: &FinishedPlanting,
    outcome: &RunOutcome,
    (site, phase): (EffectSiteId, HookPhase),
    tag: &str,
) {
    let declared = planted.surplus_candidate_pin;
    let fixture = &planted.fixture;
    assert!(
        finalization_effects(outcome)
            .iter()
            .filter(|effect| !effect
                .sites
                .contains(&EffectSiteId::Lock(LockSite::Release)))
            .all(|effect| (effect.planted)(planted) != (effect.done)(planted)),
        "{tag}: the residue each step prunes is there to be pruned, and nothing stands \
         where the plant left none"
    );
    assert_eq!(
        candidate_pins_on_disk(fixture).len(),
        usize::from(declared),
        "{tag}: a candidate-prepared pin stands only where the cell declares the damage"
    );
    let before = fixture.log_bytes();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(fixture, &runtime, &certifies);

    let faulted = harness();
    let mut armed = ArmedFinalization::new(&faulted, (site, phase));
    let (result, _) = resume_with(fixture, &mut armed, &given);
    let error = message(&result.expect_err("the fault ends the command"));
    let survivable = site == EffectSiteId::Lock(LockSite::Release);
    if survivable {
        assert!(
            error.contains("already finished as") && error.contains("finalized"),
            "{tag}: the release's fault is absorbed and the resume refuses: {error}"
        );
    } else {
        assert!(
            !error.contains("already finished"),
            "{tag}: the faulted resume did not reach the refusal: {error}"
        );
    }
    assert!(
        faulted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .observed(site, phase),
        "{tag}: the armed site was reached, or the fault proved nothing"
    );
    assert_eq!(fixture.log_bytes(), before, "{tag}: nothing appended");
    planted
        .answer_files
        .assert_untouched(&format!("{tag}: after the fault"));
    assert!(
        wait_for_cleanup_hold_release(&fixture.public()),
        "{tag}: the run's cleanup lease is still held"
    );
    assert_finalization_order(planted, &faulted, outcome, (site, phase), tag);

    let second = harness();
    let (result, _) = resume(fixture, &second, &given);
    let text = message(&result.expect_err("the next resume finalizes then refuses"));
    if survivable {
        assert!(text.contains("already current"), "{tag}: {text}");
    } else {
        assert!(
            text.contains("already finished as") && text.contains("finalized"),
            "{tag}: {text}"
        );
    }
    assert_eq!(
        second.lock().unwrap_or_else(PoisonError::into_inner).count(
            EffectSiteId::Ref(RefSite::DeleteCandidatePin),
            HookPhase::Before
        ),
        u32::from(declared && phase == HookPhase::Before),
        "{tag}: the next resume deletes a candidate-prepared pin only where the cell \
         declared one and the fault came before its deletion"
    );
    assert_finalized(planted, outcome, tag);
    assert_eq!(fixture.log_bytes(), before, "{tag}: still nothing appended");

    assert!(
        wait_for_cleanup_hold_release(&fixture.public()),
        "{tag}: the run's cleanup lease is still held"
    );
    let report_bytes = std::fs::read(fixture.public().join("report.json"))
        .expect("the report the second resume left current");
    let leftover = plant_report_leftover(fixture);
    let staging = leftover
        .parent()
        .expect("the staged file is inside the staging directory")
        .to_path_buf();
    let third = harness();
    let (result, _) = resume(fixture, &third, &given);
    let text = message(&result.expect_err("a finalized run refuses again"));
    assert!(text.contains("already current"), "{tag}: {text}");
    let seen = third.lock().unwrap_or_else(PoisonError::into_inner);
    for site in [
        EffectSiteId::RunDir(RunDirSite::WriteReport),
        EffectSiteId::Report(crate::topology::effects::ReportSite::Write),
    ] {
        for phase in [HookPhase::Before, HookPhase::After] {
            assert!(
                seen.observed(site, phase),
                "{tag}: a converged finalization finds the report current and takes its \
                 directory barrier through `{site}` ({phase}), the fresh branch's since \
                 round 5"
            );
        }
    }
    assert_eq!(
        std::fs::read(fixture.public().join("report.json")).expect("the report stands"),
        report_bytes,
        "{tag}: and writes nothing: the report is byte-identical"
    );
    assert!(
        !leftover.exists(),
        "{tag}: the staged file a dead writer left before this resume is gone after the \
         fresh branch"
    );
    assert!(
        !staging.exists(),
        "{tag}: the directory its record names is gone after the fresh branch"
    );
    assert!(
        !rundir::report_staging_record(&fixture.private()).exists(),
        "{tag}: the record naming that directory is gone after the fresh branch"
    );
    assert!(
        !planted.report_leftover.exists()
            && rundir::report_staging_leftovers(&fixture.public(), &fixture.private())
                .expect("listed")
                .is_empty(),
        "{tag}: nothing was staged, and the staged report a dead writer left before this \
         resume is reclaimed on the fresh branch too"
    );
    for site in [
        EffectSiteId::Worktree(WorktreeSite::Remove),
        EffectSiteId::Snapshot(crate::topology::effects::SnapshotSite::Remove),
        EffectSiteId::Worktree(WorktreeSite::RemoveStaging),
        EffectSiteId::Ref(RefSite::DeletePreparedPin),
        EffectSiteId::Ref(RefSite::DeleteCandidatePin),
        EffectSiteId::Ref(RefSite::DeleteCandidatesRef),
    ] {
        assert!(
            !seen.touched(site),
            "{tag}: a converged finalization runs `{site}` again"
        );
    }
    assert!(
        seen.observed(EffectSiteId::Lock(LockSite::Release), HookPhase::After),
        "{tag}: a converged finalization still releases the run lock through the funnel"
    );
    planted
        .answer_files
        .assert_untouched(&format!("{tag}: after the repeated finalization"));
    assert_objects_kept(planted, &format!("{tag}: after the repeated finalization"));
}

pub(in super::super) fn fault_at_every_finalization_cell(part: HookPhase) {
    for outcome in [RunOutcome::Halted, RunOutcome::Complete] {
        let mut cells = 0;
        for (site, phase) in finalization_sites(&outcome) {
            if phase != part {
                continue;
            }
            if site == EffectSiteId::Ref(RefSite::DeleteCandidatePin) {
                continue;
            }
            let tag = format!("{outcome:?}/{site}/{phase}");
            let planted = plant_finished_run_with(
                &format!("finalize-kill-{phase}-{cells}-{}", outcome_short(&outcome)),
                outcome.clone(),
                if outcome == RunOutcome::Complete {
                    AlphaEnd::Published
                } else {
                    AlphaEnd::Queued
                },
                FinishedResidue {
                    snapshot: true,
                    staging: true,
                    prepared_pin: true,
                },
            );
            assert!(
                !planted.surplus_candidate_pin
                    && candidate_pins_on_disk(&planted.fixture).is_empty(),
                "{tag}: this matrix plants no damage: the finished run's planting completed \
                 alpha's promotion, and no candidate-prepared pin stands"
            );
            cells += 1;
            fault_at_a_finalization_cell_and_converge(&planted, &outcome, (site, phase), &tag);
        }
        assert_eq!(
            cells,
            if outcome == RunOutcome::Complete {
                24 / 2
            } else {
                22 / 2
            },
            "{outcome:?}/{part}: both phases of every effect's site but the candidate-prepared \
             pin's, the report's two sites among them, are 24 cells at Complete and 22 at \
             Halted; `finalization_sites` yields both phases of every site, so this phase's \
             part runs half of them and the other phase's part the other half"
        );
    }
}
