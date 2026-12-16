use super::*;

#[test]
fn a_fault_inside_the_candidate_pin_sweep_over_a_declared_pin_stops_finalization_and_the_next_resume_converges()
 {
    let site = EffectSiteId::Ref(RefSite::DeleteCandidatePin);
    for outcome in [RunOutcome::Halted, RunOutcome::Complete] {
        for phase in [HookPhase::Before, HookPhase::After] {
            let tag = format!("{outcome:?}/{site}/{phase}");
            let planted = with_a_candidate_pin_no_crash_leaves(plant_finished_run_with(
                &format!(
                    "finalize-fault-declared-pin-{}-{phase}",
                    outcome_short(&outcome)
                ),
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
            ));
            fault_at_a_finalization_cell_and_converge(&planted, &outcome, (site, phase), &tag);
        }
    }
}

#[test]
fn a_fault_at_a_staging_leftovers_own_removal_stops_finalization_and_the_next_resume_converges() {
    use crate::topology::effects::SnapshotSite;
    for outcome in [RunOutcome::Halted, RunOutcome::Complete] {
        for (kind, site) in [
            ("task", EffectSiteId::Worktree(WorktreeSite::RemoveIntent)),
            (
                "snapshot",
                EffectSiteId::Snapshot(SnapshotSite::RemoveIntent),
            ),
            (
                "staging",
                EffectSiteId::Worktree(WorktreeSite::RemoveStagingIntent),
            ),
        ] {
            for phase in [HookPhase::Before, HookPhase::After] {
                let tag = format!("{outcome:?}/{kind}/{phase}");
                let planted = plant_finished_run_with(
                    &format!(
                        "leftover-fault-{kind}-{}-{}",
                        outcome_short(&outcome),
                        if phase == HookPhase::Before {
                            "before"
                        } else {
                            "after"
                        }
                    ),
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
                let fixture = &planted.fixture;
                let manager = fixture.manager();
                let intents = manager.execution_root().join("intents");
                let leftovers: BTreeMap<&str, PathBuf> = ["task", "snapshot", "staging"]
                    .into_iter()
                    .map(|leftover| {
                        let path =
                            intents.join(format!(".stage-{leftover}-{}.tmp", crate::ulid::ulid()));
                        crate::workspace_manager::fixture::write_file(&path, b"{\"half\":");
                        (leftover, path)
                    })
                    .collect();
                let faulted_leftover = &leftovers[kind];
                let before = fixture.log_bytes();
                let runtime = runtime_holding_the_record();
                let certifies = AlwaysCertifies;
                let given = Given::healthy(fixture, &runtime, &certifies);

                let faulted = harness();
                let mut armed = ArmedFinalization::answering_at_nth(
                    &faulted,
                    (site, phase),
                    Injection::Error,
                    2,
                );
                let (result, _) = resume_with(fixture, &mut armed, &given);
                let error = message(&result.expect_err("the fault ends the command"));
                assert!(
                    error.contains("was made to fail") && error.contains(&site.to_string()),
                    "{tag}: the error names the injected fault: {error}"
                );
                assert!(
                    !error.contains("already finished"),
                    "{tag}: the faulted resume did not reach the refusal: {error}"
                );
                assert_eq!(
                    faulted
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .count(site, phase),
                    2,
                    "{tag}: the fault fired at the leftover's own removal, the site's second \
                     occurrence after the ordinary intent's"
                );
                assert_eq!(
                    faulted_leftover.exists(),
                    phase == HookPhase::Before,
                    "{tag}: the leftover stands at a fault before its removal and is gone at one \
                     after it"
                );
                assert!(
                    manager.execution_root().exists(),
                    "{tag}: the root is not pruned past a fault inside the leftovers' removal"
                );
                assert_eq!(fixture.log_bytes(), before, "{tag}: nothing appended");
                assert!(
                    wait_for_cleanup_hold_release(&fixture.public()),
                    "{tag}: the run's cleanup lease is still held"
                );
                assert!(
                    !rundir::is_running(&fixture.public()),
                    "{tag}: the faulted resume's guard released the run lock file"
                );

                let second = harness();
                let (result, _) = resume(fixture, &second, &given);
                let text = message(&result.expect_err("the next resume finalizes then refuses"));
                assert!(
                    text.contains("already finished as") && text.contains("finalized"),
                    "{tag}: {text}"
                );
                assert!(
                    leftovers.values().all(|path| !path.exists()),
                    "{tag}: every leftover is reclaimed by the un-injected finalization"
                );
                assert_finalized(&planted, &outcome, &tag);
                assert_eq!(fixture.log_bytes(), before, "{tag}: still nothing appended");
            }
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct BarrierSeen {
    pub(super) site: EffectSiteId,
    pub(super) phase: HookPhase,
    pub(super) barriers: crate::util::BarrierCounts,
    pub(super) synced_dirs: Vec<PathBuf>,
}

type BarrierTimeline = Arc<Mutex<Vec<BarrierSeen>>>;

fn barrier_seen(
    timeline: &BarrierTimeline,
    ledger: &crate::util::DurabilityLedger,
    site: EffectSiteId,
    phase: HookPhase,
) {
    let synced_dirs = ledger
        .records()
        .into_iter()
        .filter(|record| record.step == crate::util::DurableStep::SyncedDirectory)
        .map(|record| record.path)
        .collect();
    timeline
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(BarrierSeen {
            site,
            phase,
            barriers: crate::util::barriers_on_this_thread(),
            synced_dirs,
        });
}

struct BarrierEffects {
    inner: ArmedSite,
    timeline: BarrierTimeline,
    ledger: crate::util::DurabilityLedger,
}

struct BarrierRunDir {
    inner: ArmedSite,
    timeline: BarrierTimeline,
    ledger: crate::util::DurabilityLedger,
}

pub(super) struct BarrierHooks {
    inner: HarnessTopologyHooks,
    effects: BarrierEffects,
    rundir: BarrierRunDir,
    ledger: crate::util::DurabilityLedger,
}

impl BarrierHooks {
    pub(super) fn armed(
        harness: &Arc<Mutex<HookHarness>>,
        at: (EffectSiteId, HookPhase),
        injection: Injection,
    ) -> Self {
        let timeline: BarrierTimeline = Arc::new(Mutex::new(Vec::new()));
        let ledger = crate::util::DurabilityLedger::recording();
        let armed = || ArmedSite {
            harness: Arc::clone(harness),
            at,
            injection,
            nth: 1,
            seen: 0,
            report: None,
        };
        Self {
            inner: HarnessTopologyHooks::new(Arc::clone(harness)),
            effects: BarrierEffects {
                inner: armed(),
                timeline: Arc::clone(&timeline),
                ledger: ledger.clone(),
            },
            rundir: BarrierRunDir {
                inner: armed(),
                timeline,
                ledger: ledger.clone(),
            },
            ledger,
        }
    }

    pub(super) fn timeline(&self) -> Vec<BarrierSeen> {
        self.effects
            .timeline
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(super) fn ledger_records(&self) -> Vec<crate::util::DurableRecord> {
        self.ledger.records()
    }
}

impl crate::workspace_manager::EffectHooks for BarrierEffects {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        barrier_seen(&self.timeline, &self.ledger, site, phase);
        self.inner.consult(site, phase)
    }

    fn refusal_cause(&self) -> Option<String> {
        None
    }

    fn durability_ledger(&self) -> crate::util::DurabilityLedger {
        self.ledger.clone()
    }
}

impl rundir::RunDirHooks for BarrierRunDir {
    fn hook(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        barrier_seen(&self.timeline, &self.ledger, site, phase);
        self.inner.consult(site, phase)
    }

    fn durability_ledger(&self) -> crate::util::DurabilityLedger {
        self.ledger.clone()
    }
}

impl TopologyHooks for BarrierHooks {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        &mut self.effects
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

#[test]
fn the_report_is_durable_before_any_ref_is_pruned_and_a_current_report_is_not_rewritten() {
    use crate::topology::effects::ReportSite;
    let planted = plant_finished_run_with(
        "report-durable",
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
    let report_path = fixture.public().join(rundir::REPORT);

    let first = harness();
    let mut hooks = BarrierHooks::armed(
        &first,
        (
            EffectSiteId::Ref(RefSite::DeleteCandidatesRef),
            HookPhase::Before,
        ),
        Injection::Error,
    );
    let (result, _) = resume_with(fixture, &mut hooks, &given);
    let error =
        message(&result.expect_err("the fault before the first ref deletion ends the command"));
    assert!(error.contains("was made to fail"), "{error}");
    let timeline = hooks.timeline();
    let position = |site: EffectSiteId, phase: HookPhase| {
        timeline
            .iter()
            .position(|seen| seen.site == site && seen.phase == phase)
            .unwrap_or_else(|| panic!("`{site}`/{phase} was not reached: {timeline:?}"))
    };
    let written = position(EffectSiteId::Report(ReportSite::Write), HookPhase::Before);
    let durable = position(EffectSiteId::Report(ReportSite::Write), HookPhase::After);
    assert!(written < durable);
    let before = timeline[written].barriers;
    let after = timeline[durable].barriers;
    assert!(
        after.file >= before.file + 2 && after.directory >= before.directory + 2,
        "between the report site's two phases the staging record's file and its private directory \
         and then the report's own staged file and the run directory were synced — two file \
         barriers and two directory barriers at least: {before:?} -> {after:?}"
    );
    let records = hooks.ledger_records();
    let public = fixture.public();
    let staged_report_synced = records.iter().any(|record| {
        record.step == crate::util::DurableStep::SyncedFile
            && record.path.file_name().and_then(|name| name.to_str()) == Some(rundir::REPORT)
            && record.path.parent().is_some_and(|staging| {
                staging.parent() == Some(public.as_path())
                    && staging
                        .file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.starts_with(rundir::REPORT_STAGING_PREFIX))
            })
    });
    let run_directory_synced = records.iter().any(|record| {
        record.step == crate::util::DurableStep::SyncedDirectory && record.path == public
    });
    assert!(
        staged_report_synced && run_directory_synced,
        "the report's own staged file, inside the staging directory made for the write under the \
         run directory, and the run directory itself are each on the ledger as synced — the \
         record's barriers in the private half do not stand in for them: {records:?}"
    );
    let first_deletion = timeline
        .iter()
        .position(|seen| {
            matches!(seen.site, EffectSiteId::Ref(_)) && seen.phase == HookPhase::Before
        })
        .expect("a ref deletion was reached");
    assert!(
        durable < first_deletion,
        "the report was durable before any ref was touched: {timeline:?}"
    );
    assert!(
        rundir::report_staging_leftovers(&fixture.public(), &fixture.private())
            .expect("listed")
            .is_empty(),
        "the staged report was renamed onto its name"
    );
    let bytes = std::fs::read(&report_path).expect("the report is present under its name");
    assert!(
        report_of(fixture).is_fresh_against(&bytes),
        "and it is the derived report, current by digest"
    );
    assert_eq!(
        candidates_refs_of(fixture).len(),
        1,
        "the fault stopped finalization before the candidates ref was pruned"
    );
    assert!(
        wait_for_cleanup_hold_release(&fixture.public()),
        "the run's cleanup lease is still held"
    );

    let second = harness();
    let mut hooks = BarrierHooks::armed(
        &second,
        (EffectSiteId::Lock(LockSite::Release), HookPhase::After),
        Injection::Proceed,
    );
    let (result, _) = resume_with(fixture, &mut hooks, &given);
    let text = message(&result.expect_err("the next resume finalizes then refuses"));
    assert!(
        text.contains("already current") && text.contains("finalized"),
        "{text}"
    );
    assert_fresh_branch_took_the_report_sites(
        &hooks.timeline(),
        &hooks.ledger_records(),
        &fixture.public(),
        &fixture.private(),
        "the restart",
    );
    assert_eq!(
        std::fs::read(&report_path).expect("the report stands"),
        bytes,
        "byte for byte the report the first finalization published"
    );
    assert!(
        candidates_refs_of(fixture).is_empty(),
        "and the refs are pruned behind the report the rename proved durable"
    );
    assert_finalized(&planted, &RunOutcome::Complete, "after the restart");
}

#[test]
fn an_absent_slot_directory_is_made_durably_absent_in_the_root_before_the_intent_is_removed() {
    use crate::topology::effects::LockSite;
    let planted = plant_finished_run("absent-slot-directory", RunOutcome::Complete);
    let fixture = &planted.fixture;
    let plain = |path: &Path| -> PathBuf {
        let shown = path.to_string_lossy();
        PathBuf::from(shown.strip_prefix(r"\\?\").unwrap_or(&shown))
    };
    let tasks = planted
        .beta_worktree
        .parent()
        .expect("a checkout has a parent directory")
        .to_path_buf();
    let root = plain(
        &std::fs::canonicalize(fixture.manager().execution_root())
            .expect("the execution root exists before the resume"),
    );
    let tasks_plain = root.join(
        tasks
            .file_name()
            .expect("the slot kind's directory has a name"),
    );
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(fixture, &runtime, &certifies);
    let fault = crate::util::fail_barriers_at(&tasks);
    let (result, _) = resume(fixture, &harness(), &given);
    let error = message(
        &result.expect_err("the first resume removes the checkout and its barrier refuses"),
    );
    assert!(error.contains("injected barrier fault"), "{error}");
    assert!(
        !planted.beta_worktree.exists()
            && fixture
                .manager()
                .intents()
                .expect("intents")
                .contains(&planted.beta_slot),
        "the checkout is gone, its deletion unproven, and the intent stands"
    );
    assert!(
        wait_for_cleanup_hold_release(&fixture.public()),
        "the run's cleanup lease is still held"
    );
    drop(fault);
    crate::workspace_manager::fixture::remove_dir(&tasks);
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
    let records = hooks.ledger_records();
    let barrier = records
        .iter()
        .find(|record| {
            record.step == crate::util::DurableStep::SyncedDirectory
                && plain(&record.path) == root
                && record
                    .entry
                    .as_ref()
                    .is_some_and(|entry| plain(&entry.path) == tasks_plain)
        })
        .unwrap_or_else(|| {
            panic!(
                "the execution root was synced with the absent slot directory observed in the \
                 statement before the barrier: {records:?}"
            )
        });
    assert_eq!(
        barrier.entry.as_ref().map(|entry| entry.present),
        Some(false),
        "the slot kind's directory was absent at the instant of the barrier, its absence made \
         durable in the root before the intent went"
    );
    assert_finalized(&planted, &RunOutcome::Complete, "after the resume");
}

#[track_caller]
fn assert_no_ref_site(timeline: &[BarrierSeen], tag: &str) {
    assert!(
        timeline
            .iter()
            .all(|seen| !matches!(seen.site, EffectSiteId::Ref(_))),
        "{tag}: no ref site was reached: {timeline:?}"
    );
}

#[track_caller]
fn assert_report_site_entered_and_not_left(timeline: &[BarrierSeen], tag: &str) {
    use crate::topology::effects::ReportSite;
    let report = EffectSiteId::Report(ReportSite::Write);
    assert!(
        timeline
            .iter()
            .any(|seen| seen.site == report && seen.phase == HookPhase::Before)
            && timeline
                .iter()
                .all(|seen| !(seen.site == report && seen.phase == HookPhase::After)),
        "{tag}: the report site was entered and not left — the barrier failed inside it: \
         {timeline:?}"
    );
}

#[track_caller]
fn assert_fresh_branch_took_the_report_sites(
    timeline: &[BarrierSeen],
    records: &[crate::util::DurableRecord],
    public: &Path,
    private: &Path,
    tag: &str,
) {
    use crate::topology::effects::ReportSite;
    let run_dir = EffectSiteId::RunDir(RunDirSite::WriteReport);
    let report = EffectSiteId::Report(ReportSite::Write);
    let position = |site: EffectSiteId, phase: HookPhase| {
        timeline
            .iter()
            .position(|seen| seen.site == site && seen.phase == phase)
            .unwrap_or_else(|| {
                panic!("{tag}: `{site}`/{phase} was not reached on the fresh branch: {timeline:?}")
            })
    };
    let outer_before = position(run_dir, HookPhase::Before);
    let inner_before = position(report, HookPhase::Before);
    let inner_after = position(report, HookPhase::After);
    let outer_after = position(run_dir, HookPhase::After);
    assert!(
        outer_before < inner_before && inner_before < inner_after && inner_after < outer_after,
        "{tag}: `Report.Write` inside `RunDir.WriteReport`, as the write is: {timeline:?}"
    );
    assert!(
        !timeline[inner_before]
            .synced_dirs
            .iter()
            .any(|dir| dir == public)
            && timeline[inner_after]
                .synced_dirs
                .iter()
                .any(|dir| dir == public),
        "{tag}: the public directory's barrier ran between the report site's two phases: {:?} \
         -> {:?}",
        timeline[inner_before].synced_dirs,
        timeline[inner_after].synced_dirs
    );
    let under_public: Vec<_> = records
        .iter()
        .filter(|record| record.path.starts_with(public))
        .collect();
    assert!(
        !under_public.is_empty()
            && under_public
                .iter()
                .all(|record| record.step == crate::util::DurableStep::SyncedDirectory),
        "{tag}: under the public directory the fresh branch synced and staged, wrote or renamed \
         nothing: {under_public:?}"
    );
    assert!(
        rundir::report_staging_leftovers(public, private)
            .expect("listed")
            .is_empty(),
        "{tag}: no staged report"
    );
}

#[test]
fn a_report_directory_barrier_that_fails_refuses_pruning_on_every_resume_until_it_holds() {
    for (outcome, alpha) in [
        (RunOutcome::Complete, AlphaEnd::Published),
        (RunOutcome::Halted, AlphaEnd::Queued),
    ] {
        let tag = outcome_short(&outcome);
        let planted = plant_finished_run_with(
            &format!("report-dir-barrier-fault-{tag}"),
            outcome.clone(),
            alpha,
            FinishedResidue {
                snapshot: true,
                staging: true,
                prepared_pin: true,
            },
        );
        let planted = with_a_candidate_pin_no_crash_leaves(planted);
        let fixture = &planted.fixture;
        let runtime = runtime_holding_the_record();
        let certifies = AlwaysCertifies;
        let given = Given::healthy(fixture, &runtime, &certifies);
        let report_path = fixture.public().join(rundir::REPORT);
        let no_injection = (EffectSiteId::Lock(LockSite::Release), HookPhase::After);
        let pins_before = pins_of(fixture);
        assert_eq!(
            pins_before.len(),
            2,
            "{tag}: a prepared pin and a candidate-prepared pin stand to be pruned"
        );
        rundir::sync_report_dir(&fixture.public(), &fixture.private(), &mut NoHooks)
            .expect("the planted dead writer's leftover is reclaimed before the fault is armed");
        let fault = crate::util::fail_barriers_at(&fixture.public());

        let first = harness();
        let mut hooks = BarrierHooks::armed(&first, no_injection, Injection::Proceed);
        let (result, _) = resume_with(fixture, &mut hooks, &given);
        let error = message(&result.expect_err("the failed directory barrier ends the command"));
        assert!(error.contains("injected barrier fault"), "{tag}: {error}");
        let timeline = hooks.timeline();
        assert_report_site_entered_and_not_left(
            &timeline,
            &format!("{tag}: the first finalization"),
        );
        assert_no_ref_site(&timeline, &format!("{tag}: the first finalization"));
        let bytes =
            std::fs::read(&report_path).expect("the renamed report is visible under its name");
        assert!(
            report_of(fixture).is_fresh_against(&bytes),
            "{tag}: and current by digest — the shape the next resume takes the fresh branch on"
        );
        assert_eq!(
            rundir::report_staging_leftovers(&fixture.public(), &fixture.private())
                .expect("listed"),
            vec![rundir::report_staging_record(&fixture.private())],
            "{tag}: the record of the staging directory the publication removed outlives the \
             refused barrier, and nothing else of the protocol is left"
        );
        assert_eq!(
            candidates_refs_of(fixture).len(),
            1,
            "{tag}: the candidates ref stands: nothing was pruned behind an unproven name"
        );
        assert_eq!(
            pins_of(fixture),
            pins_before,
            "{tag}: and both pin families stand"
        );
        assert!(
            wait_for_cleanup_hold_release(&fixture.public()),
            "{tag}: the run's cleanup lease is still held"
        );

        let second = harness();
        let mut hooks = BarrierHooks::armed(&second, no_injection, Injection::Proceed);
        let (result, _) = resume_with(fixture, &mut hooks, &given);
        let error = message(&result.expect_err(
            "the fresh report's name is still not proven durable: the barrier refuses again",
        ));
        assert!(error.contains("injected barrier fault"), "{tag}: {error}");
        let timeline = hooks.timeline();
        assert_report_site_entered_and_not_left(
            &timeline,
            &format!(
                "{tag}: the restart's fresh branch, whose barrier runs inside the report site"
            ),
        );
        assert_no_ref_site(&timeline, &format!("{tag}: the restart"));
        assert_eq!(
            std::fs::read(&report_path).expect("the report stands"),
            bytes,
            "{tag}: a current report is not rewritten"
        );
        assert_eq!(
            candidates_refs_of(fixture).len(),
            1,
            "{tag}: the candidates ref still stands"
        );
        assert_eq!(
            pins_of(fixture),
            pins_before,
            "{tag}: both pin families still stand"
        );
        assert!(
            wait_for_cleanup_hold_release(&fixture.public()),
            "{tag}: the run's cleanup lease is still held"
        );

        drop(fault);
        let third = harness();
        let mut hooks = BarrierHooks::armed(&third, no_injection, Injection::Proceed);
        let (result, _) = resume_with(fixture, &mut hooks, &given);
        let text = message(&result.expect_err("with the barrier holding, finalize then refuse"));
        assert!(
            text.contains("already current") && text.contains("finalized"),
            "{tag}: {text}"
        );
        let timeline = hooks.timeline();
        assert_fresh_branch_took_the_report_sites(
            &timeline,
            &hooks.ledger_records(),
            &fixture.public(),
            &fixture.private(),
            &format!("{tag}: the barrier held"),
        );
        let first_deletion = timeline
            .iter()
            .position(|seen| {
                matches!(seen.site, EffectSiteId::Ref(_)) && seen.phase == HookPhase::Before
            })
            .expect("a ref deletion was reached");
        assert!(
            timeline[first_deletion]
                .synced_dirs
                .iter()
                .any(|dir| *dir == fixture.public()),
            "{tag}: the public directory was synced before the first ref deletion: {:?}",
            timeline[first_deletion].synced_dirs
        );
        assert_eq!(
            std::fs::read(&report_path).expect("the report stands"),
            bytes,
            "{tag}: byte for byte"
        );
        assert_finalized(
            &planted,
            &outcome,
            &format!("{tag}: after the barrier held"),
        );
    }
}

#[test]
fn a_report_rename_without_directory_sync_is_proven_before_pruning() {
    use crate::topology::effects::ReportSite;
    for (outcome, alpha) in [
        (RunOutcome::Complete, AlphaEnd::Published),
        (RunOutcome::Halted, AlphaEnd::Queued),
    ] {
        let tag = outcome_short(&outcome);
        let planted = plant_finished_run_with(
            &format!("report-rename-unsynced-{tag}"),
            outcome.clone(),
            alpha,
            FinishedResidue {
                snapshot: true,
                staging: true,
                prepared_pin: true,
            },
        );
        let planted = with_a_candidate_pin_no_crash_leaves(planted);
        let fixture = &planted.fixture;
        let runtime = runtime_holding_the_record();
        let certifies = AlwaysCertifies;
        let given = Given::healthy(fixture, &runtime, &certifies);
        let report_path = fixture.public().join(rundir::REPORT);
        let pins_before = pins_of(fixture);
        assert_eq!(
            pins_before.len(),
            2,
            "{tag}: a prepared pin and a candidate-prepared pin stand to be pruned"
        );
        rundir::sync_report_dir(&fixture.public(), &fixture.private(), &mut NoHooks)
            .expect("the planted dead writer's leftover is reclaimed before the fault is armed");

        {
            let _fault = crate::util::fail_barriers_at(&fixture.public());
            let first = harness();
            let (result, _) = resume(fixture, &first, &given);
            let error =
                message(&result.expect_err("the failed directory barrier ends the command"));
            assert!(error.contains("injected barrier fault"), "{tag}: {error}");
        }
        let bytes =
            std::fs::read(&report_path).expect("the rename landed: the report is under its name");
        assert!(
            report_of(fixture).is_fresh_against(&bytes),
            "{tag}: and current by digest"
        );
        assert_eq!(
            candidates_refs_of(fixture).len(),
            1,
            "{tag}: the candidates ref stands"
        );
        assert_eq!(
            pins_of(fixture),
            pins_before,
            "{tag}: both pin families stand"
        );
        assert!(
            wait_for_cleanup_hold_release(&fixture.public()),
            "{tag}: the run's cleanup lease is still held"
        );

        let armed = harness();
        let mut hooks = BarrierHooks::armed(
            &armed,
            (EffectSiteId::Report(ReportSite::Write), HookPhase::Before),
            Injection::Error,
        );
        let (result, _) = resume_with(fixture, &mut hooks, &given);
        let error = message(&result.expect_err(
            "an injected error at the report site's before phase ends the restart before its \
             barrier",
        ));
        assert!(
            error.contains("was made to fail") && error.contains("Report.Write"),
            "{tag}: the error names the injected coordinate: {error}"
        );
        let timeline = hooks.timeline();
        assert!(
            timeline.iter().any(|seen| {
                seen.site == EffectSiteId::Report(ReportSite::Write)
                    && seen.phase == HookPhase::Before
            }),
            "{tag}: the armed coordinate was observed on the fresh branch: {timeline:?}"
        );
        assert!(
            timeline.iter().any(|seen| {
                seen.site == EffectSiteId::RunDir(RunDirSite::WriteReport)
                    && seen.phase == HookPhase::Before
            }),
            "{tag}: inside `RunDir.WriteReport`, as the write is: {timeline:?}"
        );
        assert!(
            timeline.iter().all(|seen| seen.phase != HookPhase::After
                || !(seen.site == EffectSiteId::Report(ReportSite::Write)
                    || seen.site == EffectSiteId::RunDir(RunDirSite::WriteReport))),
            "{tag}: neither report site was left: {timeline:?}"
        );
        assert_no_ref_site(&timeline, &format!("{tag}: the refused coordinate"));
        assert!(
            hooks
                .ledger_records()
                .iter()
                .all(|record| !record.path.starts_with(fixture.public())),
            "{tag}: nothing under the public directory was synced, staged or renamed: the \
             barrier was never reached: {:?}",
            hooks.ledger_records()
        );
        assert_eq!(
            std::fs::read(&report_path).expect("the report stands"),
            bytes,
            "{tag}: byte for byte"
        );
        assert_eq!(
            candidates_refs_of(fixture).len(),
            1,
            "{tag}: the candidates ref stands behind the refused coordinate"
        );
        assert_eq!(
            pins_of(fixture),
            pins_before,
            "{tag}: and both pin families stand"
        );
        assert!(
            wait_for_cleanup_hold_release(&fixture.public()),
            "{tag}: the run's cleanup lease is still held"
        );

        let second = harness();
        let mut hooks = BarrierHooks::armed(
            &second,
            (EffectSiteId::Lock(LockSite::Release), HookPhase::After),
            Injection::Proceed,
        );
        let (result, _) = resume_with(fixture, &mut hooks, &given);
        let text = message(&result.expect_err("the restart finalizes then refuses"));
        assert!(
            text.contains("already current") && text.contains("finalized"),
            "{tag}: {text}"
        );
        let timeline = hooks.timeline();
        assert_fresh_branch_took_the_report_sites(
            &timeline,
            &hooks.ledger_records(),
            &fixture.public(),
            &fixture.private(),
            &format!("{tag}: the restart"),
        );
        let first_deletion = timeline
            .iter()
            .position(|seen| {
                matches!(seen.site, EffectSiteId::Ref(_)) && seen.phase == HookPhase::Before
            })
            .expect("a ref deletion was reached");
        let synced = &timeline[first_deletion].synced_dirs;
        assert!(
            synced.iter().any(|dir| *dir == fixture.public()),
            "{tag}: the public directory — that directory, not a count of directories — was \
             synced before the first ref deletion: {synced:?}"
        );
        let at_public: Vec<_> = hooks
            .ledger_records()
            .into_iter()
            .filter(|record| record.path.starts_with(fixture.public()))
            .collect();
        assert!(
            !at_public.is_empty()
                && at_public
                    .iter()
                    .all(|record| record.step == crate::util::DurableStep::SyncedDirectory),
            "{tag}: under the public directory the restart synced and staged or renamed \
             nothing: {at_public:?}"
        );
        assert_eq!(
            std::fs::read(&report_path).expect("the report stands"),
            bytes,
            "{tag}: byte for byte"
        );
        assert_finalized(&planted, &outcome, &format!("{tag}: after the restart"));
    }
}

#[test]
fn fresh_report_hook_errors_stop_cleanup_and_retry() {
    use crate::topology::effects::ReportSite;
    for (outcome, alpha) in [
        (RunOutcome::Complete, AlphaEnd::Published),
        (RunOutcome::Halted, AlphaEnd::Queued),
    ] {
        let tag = outcome_short(&outcome);
        let planted = plant_finished_run_with(
            &format!("fresh-report-hooks-{tag}"),
            outcome.clone(),
            alpha,
            FinishedResidue {
                snapshot: true,
                staging: true,
                prepared_pin: true,
            },
        );
        let planted = with_a_candidate_pin_no_crash_leaves(planted);
        let fixture = &planted.fixture;
        let runtime = runtime_holding_the_record();
        let certifies = AlwaysCertifies;
        let given = Given::healthy(fixture, &runtime, &certifies);
        let report_path = fixture.public().join(rundir::REPORT);
        let pins_before = pins_of(fixture);
        assert_eq!(
            pins_before.len(),
            2,
            "{tag}: a prepared pin and a candidate-prepared pin stand to be pruned"
        );
        rundir::sync_report_dir(&fixture.public(), &fixture.private(), &mut NoHooks)
            .expect("the planted dead writer's leftover is reclaimed before the fault is armed");

        {
            let _fault = crate::util::fail_barriers_at(&fixture.public());
            let first = harness();
            let (result, _) = resume(fixture, &first, &given);
            let error =
                message(&result.expect_err("the failed directory barrier ends the command"));
            assert!(error.contains("injected barrier fault"), "{tag}: {error}");
        }
        let bytes =
            std::fs::read(&report_path).expect("the rename landed: the report is under its name");
        assert!(
            report_of(fixture).is_fresh_against(&bytes),
            "{tag}: and current by digest"
        );
        assert!(
            wait_for_cleanup_hold_release(&fixture.public()),
            "{tag}: the run's cleanup lease is still held"
        );

        for (site, phase) in [
            (
                EffectSiteId::RunDir(RunDirSite::WriteReport),
                HookPhase::Before,
            ),
            (EffectSiteId::Report(ReportSite::Write), HookPhase::Before),
            (EffectSiteId::Report(ReportSite::Write), HookPhase::After),
            (
                EffectSiteId::RunDir(RunDirSite::WriteReport),
                HookPhase::After,
            ),
        ] {
            let cell = format!("{tag}/{site}/{phase}");
            let armed = harness();
            let mut hooks = BarrierHooks::armed(&armed, (site, phase), Injection::Error);
            let (result, _) = resume_with(fixture, &mut hooks, &given);
            let error = message(&result.expect_err(
                "an injected error at a report coordinate of the fresh branch ends the restart",
            ));
            assert!(
                error.contains("was made to fail")
                    && error.contains(&site.to_string())
                    && error.contains(&phase.to_string()),
                "{cell}: the error names the injected coordinate: {error}"
            );
            let timeline = hooks.timeline();
            assert!(
                timeline
                    .iter()
                    .any(|seen| seen.site == site && seen.phase == phase),
                "{cell}: the armed coordinate was observed on the fresh branch: {timeline:?}"
            );
            assert_no_ref_site(&timeline, &cell);
            assert_eq!(
                std::fs::read(&report_path).expect("the report stands"),
                bytes,
                "{cell}: the report is byte-identical"
            );
            assert_eq!(
                rundir::report_staging_leftovers(&fixture.public(), &fixture.private())
                    .expect("listed"),
                if phase == HookPhase::Before {
                    vec![rundir::report_staging_record(&fixture.private())]
                } else {
                    Vec::new()
                },
                "{cell}: nothing was staged; the record of the directory the first finalization \
                 removed before its refused barrier stands until the fresh branch's reclaim, \
                 between the report site's two phases, takes the barrier and removes it"
            );
            assert_eq!(
                candidates_refs_of(fixture).len(),
                1,
                "{cell}: the candidates ref stands behind the refused coordinate"
            );
            assert_eq!(
                pins_of(fixture),
                pins_before,
                "{cell}: both pin families stand"
            );
            assert!(
                wait_for_cleanup_hold_release(&fixture.public()),
                "{cell}: the run's cleanup lease is still held"
            );
        }

        let restart = harness();
        let mut hooks = BarrierHooks::armed(
            &restart,
            (EffectSiteId::Lock(LockSite::Release), HookPhase::After),
            Injection::Proceed,
        );
        let (result, _) = resume_with(fixture, &mut hooks, &given);
        let text = message(&result.expect_err("the unarmed restart finalizes then refuses"));
        assert!(
            text.contains("already current") && text.contains("finalized"),
            "{tag}: {text}"
        );
        assert_fresh_branch_took_the_report_sites(
            &hooks.timeline(),
            &hooks.ledger_records(),
            &fixture.public(),
            &fixture.private(),
            &format!("{tag}: the unarmed restart"),
        );
        assert_eq!(
            std::fs::read(&report_path).expect("the report stands"),
            bytes,
            "{tag}: byte for byte"
        );
        assert_finalized(
            &planted,
            &outcome,
            &format!("{tag}: after the unarmed restart"),
        );
    }
}

#[test]
fn a_kill_inside_finalization_after_the_execution_root_is_removed_converges_on_the_next_resume() {
    let planted = plant_finished_run_with(
        "finalize-kill-inside",
        RunOutcome::Complete,
        AlphaEnd::Published,
        FinishedResidue {
            snapshot: true,
            staging: true,
            prepared_pin: true,
        },
    );
    let fixture = &planted.fixture;
    let before = fixture.log_bytes();
    kill_inside_finalization(
        &planted,
        (
            EffectSiteId::Worktree(WorktreeSite::RemoveExecutionRoot),
            HookPhase::After,
        ),
        "Complete/Worktree.RemoveExecutionRoot/after, the single real kill",
    );
    assert_eq!(fixture.log_bytes(), before, "the death appended nothing");
    let effects = finalization_effects(&RunOutcome::Complete);
    for effect in &effects {
        assert!(
            (effect.done)(&planted),
            "`{}` ({}) was done before the kill, or the kill landed earlier than armed",
            effect
                .sites
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("+"),
            effect.label
        );
    }
    assert!(
        !rundir::is_running(&fixture.public()),
        "the run lock went with the dead process"
    );
    assert_objects_kept(&planted, "after the kill, before the restart");

    let (text, released) = resume_in_a_fresh_process(
        &planted,
        "Complete/Worktree.RemoveExecutionRoot/after, the single real kill",
    );
    assert!(text.contains("already current"), "{text}");
    assert_finalized(&planted, &RunOutcome::Complete, "after the kill");
    assert_eq!(fixture.log_bytes(), before, "still nothing appended");
    assert!(
        released,
        "the converging resume released the run lock through the funnel"
    );
    assert!(
        !fixture.manager().execution_root().exists(),
        "the root the child removed stays removed"
    );
}

#[test]
fn a_kill_inside_the_candidate_pin_sweep_over_a_declared_pin_converges_on_the_next_resume() {
    let site = EffectSiteId::Ref(RefSite::DeleteCandidatePin);
    for outcome in [RunOutcome::Halted, RunOutcome::Complete] {
        for phase in [HookPhase::Before, HookPhase::After] {
            let tag = format!("{outcome:?}/{site}/{phase}");
            let planted = with_a_candidate_pin_no_crash_leaves(plant_finished_run_with(
                &format!(
                    "finalize-killed-declared-pin-{}-{phase}",
                    outcome_short(&outcome)
                ),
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
            ));
            kill_at_a_finalization_cell_and_converge(&planted, &outcome, (site, phase), &tag);
        }
    }
}
