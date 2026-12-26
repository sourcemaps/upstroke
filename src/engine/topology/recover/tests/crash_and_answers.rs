#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

// Keep the paths used by the recovery test entry points and shared fixtures.
pub(super) use super::resume_core::{
    a_resume_over_a_creation_that_stopped_after_its_marker_was_removed_converges,
    run_an_error_after_the_logs_torn_tail_is_truncated_refuses_the_resume_before_any_effect_and_the_next_resume_converges,
    upstroke_refs_on_disk,
};
pub(super) use super::verification::{
    a_kill_at_the_answer_ingestion_converges_on_the_next_incarnation, answers_of,
    run_a_binding_answer_naming_no_frozen_option_is_refused_before_any_append,
    run_answer_ingest_kill_child,
};

pub(super) fn run_recovery_kill_child() {
    let repo_root = PathBuf::from(
        crate::util::test_ambient::env_var("UPSTROKE_TEST_KILL_REPO")
            .expect("the parent names the repository"),
    );
    let git_dir = PathBuf::from(
        crate::util::test_ambient::env_var("UPSTROKE_TEST_KILL_GITDIR")
            .expect("the parent names the git dir"),
    );
    let repo_key = RepoKey::v1(&std::fs::canonicalize(&git_dir).expect("the git dir exists"));

    let harness = harness();
    harness
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .arm(
            EffectSiteId::Event(EventSite::Append),
            SubEffectPoint::Written,
            InjectionMode::Kill,
        )
        .expect("the Written point supports a kill");
    let mut hooks = HarnessTopologyHooks::new(harness);
    let runtime = runtime_holding_the_record();
    let liveness = FakeOwnerLiveness::new();
    let view = DisposableDirView::new(ContainerTrace::default());
    let certifies = AlwaysCertifies;
    let incarnation = IncarnationId(RESUMER.to_owned());
    let today = container_selection();
    let refs = RecordingRefs::with_log(
        &rundir::public_dir(&repo_root, RUN_ID).join(rundir::EVENT_LOG),
        RefShape::Direct,
        None,
    );
    let mut warnings = Vec::new();

    let root = RootDerived::derive_with(&repo_root, RUN_ID, None, TOPOLOGY_SCHEMA)
        .expect("(a0) derives in the child");
    let manager = crate::workspace_manager::WorkspaceManager::derive(
        &repo_root,
        root.private_root(),
        RUN_ID,
        RESUMER,
    )
    .expect("the child's repository and private root are real directories");
    let _ = run_recovery_order(
        root,
        &ResumeSeams {
            repo_root: &repo_root,
            worktree_git_dir: &git_dir,
            repo_key: &repo_key,
            incarnation: &incarnation,
            inputs: FrozenInputs {
                plan: plan(),
                normalized_plan_digest: "sha256:aaaa".to_owned(),
            },
            today: &today,
            runtime: &runtime,
            liveness: &liveness,
            view: &view,
            preflight: &certifies,
            refs: &refs,
            manager: &manager,
            clock: &Frozen,
        },
        &mut hooks,
        &mut warnings,
    );
    unreachable!("the kill must have taken this process");
}

pub(super) fn run_kill_during_recovery_repeats_recovery() {
    let fixture = Fixture::healthy("kill-recovery");
    let before = fixture.log_bytes();

    let exe = std::env::current_exe().expect("the test binary knows where it is");
    let request = RunnerRequest {
        command: CommandSpec {
            program: exe.display().to_string(),
            args: vec![
                "--exact".to_owned(),
                "engine::topology::recover::tests::recovery_kill_child".to_owned(),
                "--ignored".to_owned(),
                "--test-threads".to_owned(),
                "1".to_owned(),
            ],
            env: [
                (
                    "UPSTROKE_TEST_KILL_REPO".to_owned(),
                    fixture.repo_root.display().to_string(),
                ),
                (
                    "UPSTROKE_TEST_KILL_GITDIR".to_owned(),
                    fixture.git_dir.display().to_string(),
                ),
            ]
            .into_iter()
            .chain(observation_export_env())
            .collect(),
            stdin: Vec::new(),
            settings_file: None,
        },
        workspace: fixture.repo_root.clone(),
        role: crate::runner::ExecutionRole::Gate,
        timeout: Duration::from_secs(120),
        agent: None,
        invocation: crate::runner::InvocationId::probe(crate::runner::ProbeTarget::Shell, 7)
            .expect("a probe identity for the spawned child"),
        credential_profile: None,
    };
    let output = crate::runner::host::HostRunner::new()
        .run_blocking(&request)
        .expect("the child runs");
    assert_ne!(
        output.code,
        Some(0),
        "the child must have died rather than finished: {output:?}"
    );
    assert!(
        !output.stdout.contains("test result:"),
        "the child printed a test result, so it finished rather than dying: {}",
        output.stdout
    );
    assert!(
        !output
            .stdout
            .contains("the kill must have taken this process"),
        "the child reached its `unreachable!`, so the injection did not kill it: {}",
        output.stdout
    );

    let after_kill = fixture.log_bytes();
    assert!(
        after_kill.len() > before.len(),
        "the kill is at `Written`, after the bytes reached the file"
    );

    const AFTER_THE_KILL: &str = "01KZTKILL00000000000000004";
    let husk = plant_husk(&fixture, AFTER_THE_KILL, false);
    assert!(husk.private.exists() && husk.public.exists());

    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let (result, _) = resume(&fixture, &harness, &given);
    let recovered = result.expect("the next process recovers");

    let seen = harness.lock().unwrap_or_else(PoisonError::into_inner);
    for site in [
        EffectSiteId::Lock(LockSite::AcquireWorktree),
        EffectSiteId::Lock(LockSite::AcquireRun),
        EffectSiteId::Event(EventSite::OpenLog),
        EffectSiteId::Event(EventSite::ProvePrefixStable),
        EffectSiteId::RunDir(RunDirSite::RemovePrivateHusk),
        EffectSiteId::RunDir(RunDirSite::RemovePublicHusk),
    ] {
        assert!(
            seen.observed(site, HookPhase::Before),
            "the repeat runs `{site}` again — a kill repeats from (a0), it does not resume from a \
             checkpoint"
        );
    }
    drop(seen);
    assert!(
        !husk.private.exists() && !husk.public.exists(),
        "and the repeat's census reclaimed the husk it found, both halves"
    );
    assert_eq!(
        recovered.resumed.epoch, 2,
        "the killed process's `run_resumed` line survived, so this resume opens the epoch after it"
    );
}

fn append_event_hooked(
    fixture: &Fixture,
    body: TopologyEventBody,
    hooks: &mut HarnessTopologyHooks,
) -> Result<(), UpstrokeError> {
    let mut warnings = Vec::new();
    let mut log = EventLog::open_hooked(
        EventSite::OpenLog,
        &fixture.log(),
        &mut warnings,
        hooks.events(),
    )?;
    let site = crate::events::log::site_for(&body);
    let (line, _) = TopologyLine::round_trip(&event(body)).expect("a valid event");
    log.append_topology_hooked(site, &line, hooks.events())
}

fn proven_durable_len(hooks: &HarnessTopologyHooks, fixture: &Fixture) -> u64 {
    hooks
        .event_observer()
        .ledger()
        .records_for(&fixture.log())
        .into_iter()
        .filter(|record| {
            matches!(
                record.step,
                crate::util::DurableStep::SyncedData | crate::util::DurableStep::SyncedFile
            )
        })
        .map(|record| record.len)
        .next_back()
        .expect("a sync was recorded")
}

fn lose_unsynced_writes(fixture: &Fixture, durable: u64) {
    let bytes = fixture.log_bytes();
    let keep = usize::try_from(durable).expect("a small fixture log");
    assert!(
        keep <= bytes.len(),
        "the ledger proved more durable than exists"
    );
    crate::workspace_manager::fixture::write_file(&fixture.log(), &bytes[..keep]);
}

fn crash_with_unsynced_merge_prepared(
    fixture: &Fixture,
    planted: &PlantedTransaction,
) -> HarnessTopologyHooks {
    let durable_before = fixture.log_bytes().len();
    let harness = harness();
    harness
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .arm(
            EffectSiteId::Event(EventSite::Append),
            SubEffectPoint::WrittenFull,
            InjectionMode::ErrorReturn,
        )
        .expect("`Event.Append` exposes `WrittenFull` with an error contract");
    let mut hooks = HarnessTopologyHooks::new(harness).recording_durability();
    let error = append_event_hooked(fixture, fast_prepared(fixture, planted), &mut hooks)
        .expect_err("the append was made to fail after the full line was written");
    assert!(
        message(&error).contains("WrittenFull"),
        "the failure is the injected one: {}",
        message(&error)
    );
    let bytes = fixture.log_bytes();
    assert!(
        bytes.len() > durable_before
            && bytes.ends_with(b"\n")
            && String::from_utf8_lossy(&bytes).contains("merge_prepared"),
        "the complete merge_prepared line reached the file"
    );
    let last = hooks
        .event_observer()
        .ledger()
        .records_for(&fixture.log())
        .pop()
        .expect("the ledger recorded the append");
    assert_eq!(
        last.step,
        crate::util::DurableStep::Wrote,
        "the write was the last thing recorded: nothing flushed or synced it"
    );
    assert_eq!(
        proven_durable_len(&hooks, fixture),
        u64::try_from(durable_before).expect("a small fixture log"),
        "the ledger proves durable exactly the prefix before the unsynced line"
    );
    hooks
}

struct ReportingHooks {
    inner: HarnessTopologyHooks,
    effects: ReportingEffects,
    events: ReportingEvents,
    rundir: ReportingRunDir,
}

struct ReportingRunDir {
    inner: rundir::HarnessHooks,
    report: PathBuf,
}

struct ReportingEffects {
    inner: crate::workspace_manager::HarnessEffects,
    report: PathBuf,
}

struct ReportingEvents {
    inner: crate::events::log::HarnessEventHooks,
    report: PathBuf,
}

pub(super) fn report(path: &Path, line: &str) {
    let mut content = std::fs::read_to_string(path).unwrap_or_default();
    content.push_str(line);
    content.push('\n');
    crate::workspace_manager::fixture::write_file(path, content.as_bytes());
}

impl ReportingHooks {
    pub(super) fn new(harness: Arc<Mutex<HookHarness>>, report: &Path) -> Self {
        Self {
            inner: HarnessTopologyHooks::new(Arc::clone(&harness)),
            effects: ReportingEffects {
                inner: crate::workspace_manager::HarnessEffects::new(Arc::clone(&harness)),
                report: report.to_path_buf(),
            },
            events: ReportingEvents {
                inner: crate::events::log::HarnessEventHooks::new(Arc::clone(&harness)),
                report: report.to_path_buf(),
            },
            rundir: ReportingRunDir {
                inner: rundir::HarnessHooks::new(harness),
                report: report.to_path_buf(),
            },
        }
    }
}

impl rundir::RunDirHooks for ReportingRunDir {
    fn hook(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        if site == EffectSiteId::RunDir(RunDirSite::RemoveMarker) && phase == HookPhase::Before {
            report(&self.report, &format!("repair {site}"));
        }
        self.inner.hook(site, phase)
    }

    fn durability_ledger(&self) -> crate::util::DurabilityLedger {
        self.inner.durability_ledger()
    }
}

impl crate::workspace_manager::EffectHooks for ReportingEffects {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        if phase == HookPhase::Before {
            if site == EffectSiteId::Ref(RefSite::CompareAndSwapIntegration) {
                report(&self.report, "cas");
            }
            if site == EffectSiteId::Worktree(WorktreeSite::CreateExecutionRoot)
                || site == EffectSiteId::Ref(RefSite::CreateIntegration)
                || site == EffectSiteId::Ref(RefSite::DeleteCandidatePin)
            {
                report(&self.report, &format!("repair {site}"));
            }
        }
        self.inner.phase(site, phase)
    }

    fn durability_ledger(&self) -> crate::util::DurabilityLedger {
        self.inner.durability_ledger()
    }

    fn refusal_cause(&self) -> Option<String> {
        self.inner.refusal_cause()
    }
}

impl crate::events::log::EventHooks for ReportingEvents {
    fn phase(&mut self, site: EventSite, phase: HookPhase) {
        self.inner.phase(site, phase);
    }

    fn point(&mut self, site: EventSite, point: SubEffectPoint, mode: InjectionMode) -> Injection {
        self.inner.point(site, point, mode)
    }

    fn written_kill_shape(&mut self, site: EventSite) -> crate::events::log::WrittenShape {
        self.inner.written_kill_shape(site)
    }

    fn durability_ledger(&self) -> crate::util::DurabilityLedger {
        self.inner.durability_ledger()
    }

    fn synced(&mut self, record: &crate::events::log::SyncRecord) {
        if record.target == crate::events::log::SyncTarget::LogFile {
            report(&self.report, &format!("synced {}", record.len));
        }
        self.inner.synced(record);
    }
}

impl TopologyHooks for ReportingHooks {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        &mut self.effects
    }

    fn rundir(&mut self) -> &mut dyn crate::rundir::RunDirHooks {
        &mut self.rundir
    }

    fn events(&mut self) -> &mut dyn crate::events::log::EventHooks {
        &mut self.events
    }

    fn container(&mut self) -> &mut dyn crate::runner::container::ContainerHooks {
        self.inner.container()
    }

    fn spawn(&mut self) -> &mut dyn crate::agent::proc::SpawnHooks {
        self.inner.spawn()
    }
}

pub(super) fn run_two_crash_kill_child() {
    let repo_root = PathBuf::from(
        crate::util::test_ambient::env_var("UPSTROKE_TEST_KILL_REPO")
            .expect("the parent names the repository"),
    );
    let git_dir = PathBuf::from(
        crate::util::test_ambient::env_var("UPSTROKE_TEST_KILL_GITDIR")
            .expect("the parent names the git dir"),
    );
    let report_path = PathBuf::from(
        crate::util::test_ambient::env_var("UPSTROKE_TEST_KILL_REPORT")
            .expect("the parent names the report"),
    );
    let repo_key = RepoKey::v1(&std::fs::canonicalize(&git_dir).expect("the git dir exists"));

    let harness = harness();
    harness
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .arm(
            EffectSiteId::Event(EventSite::Append),
            SubEffectPoint::Written,
            InjectionMode::Kill,
        )
        .expect("the Written point supports a kill");
    let mut hooks = ReportingHooks::new(harness, &report_path);
    let runtime = runtime_holding_the_record();
    let liveness = FakeOwnerLiveness::new();
    let view = DisposableDirView::new(ContainerTrace::default());
    let certifies = AlwaysCertifies;
    let incarnation = IncarnationId(RESUMER.to_owned());
    let today = container_selection();
    let mut warnings = Vec::new();

    let root = RootDerived::derive_with(&repo_root, RUN_ID, None, TOPOLOGY_SCHEMA)
        .expect("(a0) derives in the child");
    let manager = crate::workspace_manager::WorkspaceManager::derive(
        &repo_root,
        root.private_root(),
        RUN_ID,
        RESUMER,
    )
    .expect("the child's repository and private root are real directories");
    let outcome = run_recovery_order(
        root,
        &ResumeSeams {
            repo_root: &repo_root,
            worktree_git_dir: &git_dir,
            repo_key: &repo_key,
            incarnation: &incarnation,
            inputs: FrozenInputs {
                plan: plan(),
                normalized_plan_digest: "sha256:aaaa".to_owned(),
            },
            today: &today,
            runtime: &runtime,
            liveness: &liveness,
            view: &view,
            preflight: &certifies,
            refs: &manager,
            manager: &manager,
            clock: &Frozen,
        },
        &mut hooks,
        &mut warnings,
    );
    let returned = match &outcome {
        Ok(_) => "recovery returned Ok past the armed kill".to_owned(),
        Err(error) => format!("recovery returned before the armed append: {error}"),
    };
    report(&report_path, &returned);
    panic!("the kill armed at the task_merged write must have taken this process; {returned}");
}

pub(super) fn run_barrier_sync_failure_before_cas_issues_no_cas_and_converges_after_loss() {
    let fixture = Fixture::healthy("barrier-sync-fails");
    the_runs_first_resume_by_an_incarnation_that_then_dies(&fixture, "barrier-sync-fails");
    let planted = plant_queued_candidate(&fixture);
    prune_the_planted_candidate_pins(&fixture, &[ALPHA], "barrier-sync-fails");
    let first = crash_with_unsynced_merge_prepared(&fixture, &planted);
    let durable = proven_durable_len(&first, &fixture);
    drop(first);
    assert_the_creation_prefix_is_complete(&fixture, "barrier-sync-fails");
    let before = fixture.log_bytes();

    let harness = harness();
    harness
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .arm(
            EffectSiteId::Event(EventSite::OpenLog),
            SubEffectPoint::SyncPrefix,
            InjectionMode::ErrorReturn,
        )
        .expect("`Event.OpenLog` exposes `SyncPrefix` with an error contract");
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&harness)).recording_durability();
    let error = resume_with_real_refs_hooked(&fixture, &mut hooks)
        .expect_err("a barrier whose sync fails ends the command");
    let text = message(&error);
    assert!(
        text.contains("SyncPrefix"),
        "the refusal names the barrier step that failed: {text}"
    );
    assert_eq!(cas_integration_entries(&harness), 0, "no CAS was issued");
    assert_eq!(
        ref_target(&fixture, fixture.started.integration_ref.as_str()).as_deref(),
        Some(fixture.base_sha.as_str()),
        "the ref did not move"
    );
    assert_eq!(fixture.log_bytes(), before, "nothing was appended");
    assert!(
        hooks
            .event_observer()
            .ledger()
            .records_for(&fixture.log())
            .is_empty(),
        "the failed barrier synced nothing, so the unsynced line is still unsynced"
    );

    lose_unsynced_writes(&fixture, durable);
    assert!(
        !String::from_utf8_lossy(&fixture.log_bytes()).contains("merge_prepared"),
        "the unsynced line was lost"
    );
    let seams = DriveSeams::default();
    let converging = Arc::new(Mutex::new(HookHarness::new()));
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&converging));
    let (_, handle) = resume_as(&fixture, RESUMER, &runtime_holding_the_record(), &mut hooks)
        .expect("the resume after the loss converges");
    assert_no_repair_of_the_creation_prefix(&converging, "barrier-sync-fails");
    for phase in [HookPhase::Before, HookPhase::After] {
        let seen = converging.lock().unwrap_or_else(PoisonError::into_inner);
        assert!(
            seen.observed(EffectSiteId::Lock(LockSite::AcquireRun), phase)
                && seen.observed(EffectSiteId::Lock(LockSite::ProbeCleanupExclusive), phase),
            "the converging resume takes the run lock again and repeats the exclusive cleanup \
             probe ({phase})"
        );
    }
    let driven = drive_handle_observing(
        &fixture,
        handle,
        &seams,
        1,
        &driven_runner(&seams),
        &mut hooks,
        &mut |_, run| assert_log_replays_twice_equal(&fixture, Some(run.fold()), "after the loss"),
    );
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Integrated {
                key: ALPHA,
                sequence: crate::topology::events::SequenceId(0),
                ..
            }))
        ),
        "the candidate was still queued and integrated under sequence 0: {:?}",
        driven.progress
    );
    assert_eq!(merged_sequences(&fixture), vec![0]);
    assert_eq!(
        ref_target(&fixture, fixture.started.integration_ref.as_str()).as_deref(),
        Some(planted.commit.as_str())
    );
}

pub(super) fn run_unsynced_merge_prepared_two_crash_barrier_before_cas_then_power_loss_keeps_log_and_ref_agreeing()
 {
    let fixture = Fixture::healthy("two-crash");
    the_runs_first_resume_by_an_incarnation_that_then_dies(&fixture, "two-crash");
    let planted = plant_queued_candidate(&fixture);
    prune_the_planted_candidate_pins(&fixture, &[ALPHA], "two-crash");
    let first = crash_with_unsynced_merge_prepared(&fixture, &planted);
    let prefix_with_prepared = u64::try_from(fixture.log_bytes().len()).expect("a small log");
    drop(first);
    assert_the_creation_prefix_is_complete(&fixture, "two-crash");

    let report_path = fixture.root.join("two-crash-report");
    let status = crate::workspace_manager::fixture::run_kill_child(
        "engine::topology::recover::tests::two_crash_kill_child",
        &[
            ("UPSTROKE_TEST_KILL_REPO", fixture.repo_root.as_os_str()),
            ("UPSTROKE_TEST_KILL_GITDIR", fixture.git_dir.as_os_str()),
            ("UPSTROKE_TEST_KILL_REPORT", report_path.as_os_str()),
        ],
    );
    assert!(
        crate::workspace_manager::fixture::died_by_abort(&status),
        "the child must have died at the task_merged write, and it ended {status:?}; it \
         reported: {}",
        std::fs::read_to_string(&report_path).unwrap_or_default()
    );

    let reported = std::fs::read_to_string(&report_path).expect("the child reported");
    assert_eq!(
        reported.lines().collect::<Vec<_>>(),
        vec![format!("synced {prefix_with_prepared}").as_str(), "cas"],
        "the barrier's sync covered the merge_prepared line and preceded the swap, and the \
         resumed incarnation repaired nothing of the creation's prefix on the way to it"
    );
    assert_eq!(
        ref_target(&fixture, fixture.started.integration_ref.as_str()).as_deref(),
        Some(planted.commit.as_str()),
        "the swap moved the ref to the proposal"
    );
    let killed = fixture.log_bytes();
    assert!(
        u64::try_from(killed.len()).expect("a small log") > prefix_with_prepared
            && killed.ends_with(b"\n")
            && String::from_utf8_lossy(&killed).contains("task_merged"),
        "the complete task_merged line reached the file before the kill"
    );

    lose_unsynced_writes(&fixture, prefix_with_prepared);
    let surviving = String::from_utf8_lossy(&fixture.log_bytes()).into_owned();
    assert!(
        surviving.contains("merge_prepared") && !surviving.contains("task_merged"),
        "the log still contains merge_prepared and lost task_merged"
    );
    assert_eq!(
        ref_target(&fixture, fixture.started.integration_ref.as_str()).as_deref(),
        Some(planted.commit.as_str()),
        "the ref is at proposed_sha: the log and the ref agree on an authorized, completed swap"
    );

    let third = harness();
    let (_, handle) = resume_with_real_refs(&fixture, &third)
        .expect("the ref already at the proposal is recorded, not swapped again");
    assert_no_repair_of_the_creation_prefix(&third, "two-crash");
    assert_eq!(merged_sequences(&fixture), vec![0]);
    assert_eq!(cas_integration_entries(&third), 0);
    assert!(handle.fold.transaction().is_none());
    assert_eq!(handle.fold.task_state(ALPHA), Some(TaskState::Merged));
    drop(handle);

    let events = TopologyFold::parse_log(&fixture.log_bytes()).expect("parses");
    let once = TopologyFold::replay(fixture.inputs(), &events).expect("replays");
    let twice = TopologyFold::replay(fixture.inputs(), &events).expect("replays again");
    assert_eq!(once.state(), twice.state(), "replay twice equal");
}
