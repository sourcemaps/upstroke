#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

const FINALIZATION_KILL_CHILD: &str = "engine::topology::recover::tests::finalization_kill_child";

const FINALIZATION_RESUME_CHILD: &str =
    "engine::topology::recover::tests::finalization_resume_child";

const FINALIZATION_CHILD_BOUND: Duration = Duration::from_secs(120);

fn resume_the_planted_run_in_this_child(
    hooks: &mut dyn TopologyHooks,
) -> Result<(Recovered, RunHandle), UpstrokeError> {
    let repo_root = PathBuf::from(
        crate::util::test_ambient::env_var_os("UPSTROKE_TEST_KILL_REPO")
            .expect("the parent names the repository"),
    );
    let git_dir = PathBuf::from(
        crate::util::test_ambient::env_var_os("UPSTROKE_TEST_KILL_GITDIR")
            .expect("the parent names the git dir"),
    );
    let repo_key = RepoKey::v1(&std::fs::canonicalize(&git_dir).expect("the git dir exists"));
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
    run_recovery_order(
        root,
        &ResumeSeams {
            repo_root: &repo_root,
            worktree_git_dir: &git_dir,
            repo_key: &repo_key,
            incarnation: &incarnation,
            inputs: FrozenInputs {
                plan: plan_with(true),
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
        hooks,
        &mut warnings,
    )
}

pub(in super::super) fn run_finalization_kill_child() {
    let cell: (EffectSiteId, HookPhase) = serde_json::from_str(
        &crate::util::test_ambient::env_var("UPSTROKE_TEST_KILL_SITE")
            .expect("the parent names the cell"),
    )
    .expect("the cell the parent names parses");
    let report_path = PathBuf::from(
        crate::util::test_ambient::env_var_os("UPSTROKE_TEST_KILL_REPORT")
            .expect("the parent names the report"),
    );
    let harness = harness();
    let mut hooks =
        ArmedFinalization::answering(&harness, cell, Injection::Kill).reporting_to(&report_path);
    let outcome = resume_the_planted_run_in_this_child(&mut hooks);
    let returned = format!(
        "the kill inside finalization did not take this process: {:?}",
        outcome.map(|(recovered, _)| recovered)
    );
    report(&report_path, &returned);
    panic!("{returned}");
}

pub(in super::super) fn run_finalization_resume_child() {
    let report_path = PathBuf::from(
        crate::util::test_ambient::env_var_os("UPSTROKE_TEST_KILL_REPORT")
            .expect("the parent names the report"),
    );
    let harness = harness();
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&harness)).recording_durability();
    let outcome = resume_the_planted_run_in_this_child(&mut hooks);
    let released = {
        let seen = harness.lock().unwrap_or_else(PoisonError::into_inner);
        seen.observed(EffectSiteId::Lock(LockSite::Release), HookPhase::Before)
            && seen.observed(EffectSiteId::Lock(LockSite::Release), HookPhase::After)
    };
    let candidate_pin_deletions = harness
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .count(
            EffectSiteId::Ref(RefSite::DeleteCandidatePin),
            HookPhase::Before,
        );
    let resumed = serde_json::json!({
        "candidate_pin_deletions": candidate_pin_deletions,
        "refusal": outcome.as_ref().err().map(message),
        "continued": outcome.as_ref().ok().map(|(recovered, _)| format!("{recovered:?}")),
        "released_through_the_funnel": released,
    });
    report(&report_path, &resumed.to_string());
}

#[track_caller]
pub(in super::super) fn kill_inside_finalization(
    planted: &FinishedPlanting,
    cell: (EffectSiteId, HookPhase),
    tag: &str,
) -> Arc<Mutex<HookHarness>> {
    use crate::workspace_manager::fixture::{died_by_abort, run_kill_child_within};

    let fixture = &planted.fixture;
    let report_path = fixture.root.join("finalization-kill-report");
    let armed = serde_json::to_string(&cell).expect("a cell serializes");
    let Some(status) = run_kill_child_within(
        FINALIZATION_KILL_CHILD,
        &[
            ("UPSTROKE_TEST_KILL_REPO", fixture.repo_root.as_os_str()),
            ("UPSTROKE_TEST_KILL_GITDIR", fixture.git_dir.as_os_str()),
            ("UPSTROKE_TEST_KILL_SITE", std::ffi::OsStr::new(&armed)),
            ("UPSTROKE_TEST_KILL_REPORT", report_path.as_os_str()),
        ],
        FINALIZATION_CHILD_BOUND,
    ) else {
        panic!(
            "{tag}: the kill child armed at `{}` ({}) did not end within \
             {FINALIZATION_CHILD_BOUND:?}, and was killed and reaped; it reported:\n{}",
            cell.0,
            cell.1,
            std::fs::read_to_string(&report_path).unwrap_or_default()
        );
    };
    assert!(
        died_by_abort(&status),
        "{tag}: the child did not die by the kill inside finalization: {status:?}; it reported:\n{}",
        std::fs::read_to_string(&report_path).unwrap_or_default()
    );
    let consulted: Vec<(EffectSiteId, HookPhase)> = std::fs::read_to_string(&report_path)
        .expect("the child reported what it consulted")
        .lines()
        .map(|line| serde_json::from_str(line).expect("each line the child reported is a cell"))
        .collect();
    assert_eq!(
        consulted.last(),
        Some(&cell),
        "{tag}: the kill took the child at the armed cell, the last one it consulted"
    );
    let observed = harness();
    for (site, phase) in consulted {
        observed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .hook(site, phase);
    }
    observed
}

#[track_caller]
pub(in super::super) fn resume_in_a_fresh_process(
    planted: &FinishedPlanting,
    tag: &str,
) -> (String, bool) {
    use crate::workspace_manager::fixture::run_kill_child_within;

    let fixture = &planted.fixture;
    let report_path = fixture.root.join("finalization-resume-report");
    let Some(status) = run_kill_child_within(
        FINALIZATION_RESUME_CHILD,
        &[
            ("UPSTROKE_TEST_KILL_REPO", fixture.repo_root.as_os_str()),
            ("UPSTROKE_TEST_KILL_GITDIR", fixture.git_dir.as_os_str()),
            ("UPSTROKE_TEST_KILL_REPORT", report_path.as_os_str()),
        ],
        FINALIZATION_CHILD_BOUND,
    ) else {
        panic!(
            "{tag}: the resume child did not end within {FINALIZATION_CHILD_BOUND:?}, and was \
             killed and reaped; it reported:\n{}",
            std::fs::read_to_string(&report_path).unwrap_or_default()
        );
    };
    let reported = std::fs::read_to_string(&report_path).unwrap_or_default();
    assert!(
        status.success(),
        "{tag}: the resume child did not finish: {status:?}; it reported:\n{reported}"
    );
    let resumed: serde_json::Value = serde_json::from_str(reported.trim_end())
        .expect("the resume child reported one JSON object");
    let refusal = resumed
        .get("refusal")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_else(|| panic!("{tag}: the next resume did not refuse: {resumed}"));
    let released = resumed
        .get("released_through_the_funnel")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or_else(|| panic!("{tag}: the resume child reported no release: {resumed}"));
    (refusal.to_owned(), released)
}

#[track_caller]
fn candidate_pin_deletions_of_the_fresh_resume(planted: &FinishedPlanting, tag: &str) -> u64 {
    let reported = std::fs::read_to_string(planted.fixture.root.join("finalization-resume-report"))
        .unwrap_or_default();
    serde_json::from_str::<serde_json::Value>(reported.trim_end())
        .ok()
        .and_then(|resumed| {
            resumed
                .get("candidate_pin_deletions")
                .and_then(serde_json::Value::as_u64)
        })
        .unwrap_or_else(|| {
            panic!("{tag}: the resume child reported no candidate-pin count: {reported}")
        })
}

pub(in super::super) fn kill_at_a_finalization_cell_and_converge(
    planted: &FinishedPlanting,
    outcome: &RunOutcome,
    (site, phase): (EffectSiteId, HookPhase),
    tag: &str,
) {
    let declared = planted.surplus_candidate_pin;
    let pin_outlives_the_kill = declared && phase == HookPhase::Before;
    let fixture = &planted.fixture;
    let before = fixture.log_bytes();
    assert_eq!(
        candidate_pins_on_disk(fixture).len(),
        usize::from(declared),
        "{tag}: a candidate-prepared pin stands only where the cell declares the damage"
    );

    let observed = kill_inside_finalization(planted, (site, phase), tag);
    assert_eq!(
        fixture.log_bytes(),
        before,
        "{tag}: the death appended nothing"
    );
    assert_eq!(
        candidate_pins_on_disk(fixture).len(),
        usize::from(pin_outlives_the_kill),
        "{tag}: at the boundary the next resume reads, no candidate-prepared pin stands \
         beside the completed promotion but the declared one a kill before its deletion left"
    );
    planted
        .answer_files
        .assert_untouched(&format!("{tag}: after the kill"));
    assert!(
        wait_for_cleanup_hold_release(&fixture.public()),
        "{tag}: the dead child's cleanup lease is still held"
    );
    assert_finalization_order(planted, &observed, outcome, (site, phase), tag);
    let report_current = fixture.public().join("report.json").is_file();

    let (text, released) = resume_in_a_fresh_process(planted, tag);
    assert!(
        text.contains(&format!("already finished as `{}`", outcome_short(outcome)))
            && text.contains("finalized")
            && text.contains(if report_current {
                "already current"
            } else {
                "regenerated"
            }),
        "{tag}: the next resume finalizes then refuses, and writes the report only when the \
         kill came before it: {text}"
    );
    assert_eq!(
        candidate_pin_deletions_of_the_fresh_resume(planted, tag),
        u64::from(pin_outlives_the_kill),
        "{tag}: the fresh resume deletes no candidate-prepared pin but the declared one, so \
         what it repairs is what the kill at this cell left"
    );
    assert_finalized(planted, outcome, &format!("{tag}: after the kill"));
    assert_eq!(fixture.log_bytes(), before, "{tag}: still nothing appended");
    assert_eq!(
        report_of(fixture).runner,
        fixture.started.runner,
        "{tag}: the report names the recorded runner"
    );
    assert!(
        released,
        "{tag}: the converging resume released the run lock through the funnel"
    );
    let once = replayed(fixture);
    let twice = replayed(fixture);
    assert_eq!(
        once.state(),
        twice.state(),
        "{tag}: replay from disk twice equal"
    );
    assert_eq!(
        once.finished(),
        Some(outcome),
        "{tag}: the replayed log ends as the run finished"
    );
}

pub(in super::super) fn kill_at_every_finalization_cell(outcome: &RunOutcome, part: HookPhase) {
    let mut cells = 0;
    for (site, phase) in finalization_sites(outcome) {
        if phase != part {
            continue;
        }
        if site == EffectSiteId::Ref(RefSite::DeleteCandidatePin) {
            continue;
        }
        let tag = format!("{outcome:?}/{site}/{phase}");
        let planted = plant_finished_run_with(
            &format!("finalize-killed-{phase}-{cells}-{}", outcome_short(outcome)),
            outcome.clone(),
            if *outcome == RunOutcome::Complete {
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
            !planted.surplus_candidate_pin && candidate_pins_on_disk(&planted.fixture).is_empty(),
            "{tag}: this matrix plants no damage: the finished run's planting completed alpha's \
             promotion, and no candidate-prepared pin stands"
        );
        cells += 1;
        kill_at_a_finalization_cell_and_converge(&planted, outcome, (site, phase), &tag);
    }
    assert_eq!(
        cells,
        if *outcome == RunOutcome::Complete {
            24 / 2
        } else {
            22 / 2
        },
        "{outcome:?}/{part}: both phases of every effect's site but the candidate-prepared \
         pin's, the report's two sites among them, are 24 cells at Complete and 22 at Halted; \
         `finalization_sites` yields both phases of every site, so this phase's part runs half \
         of them and the other phase's part the other half"
    );
}

pub(in super::super) fn run_kill_after_run_finished_before_report() {
    use crate::engine::topology::select::Ceiling;

    let fixture = Fixture::build(
        "finalize-before-report",
        Damage {
            extra: vec![
                dispatched(),
                attempt_started(1),
                attempt_finished(
                    1,
                    AttemptSettlement::Closed {
                        transition: SettlementTransition::Failed {
                            halts_run: false,
                            reason: "the ladder ran out".to_owned(),
                        },
                        lease: LeaseDisposition::PredictedReleased,
                    },
                ),
            ],
            ..Damage::default()
        },
    );
    let manager = fixture.manager();
    let observed = harness();
    let mut armed = ArmedFinalization::new(
        &observed,
        (
            EffectSiteId::RunDir(RunDirSite::WriteReport),
            HookPhase::Before,
        ),
    );
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::new();
    with_live_run_hooked(
        &fixture,
        &mut armed,
        Ceiling::unlimited(),
        &adapters,
        |run, seams, hooks| {
            let error = run
                .step(seams, hooks)
                .expect_err("the report write faults after run_finished");
            assert!(!error.to_string().contains("already finished"), "{error}");
            assert_eq!(
                run.fold().finished(),
                Some(&RunOutcome::Complete),
                "the end is durable and folded before the report"
            );
        },
    );
    let log = TopologyFold::parse_log(&fixture.log_bytes()).expect("parses");
    assert_eq!(finished_events(&log).len(), 1, "run_finished is durable");
    assert!(
        !fixture.public().join("report.json").exists(),
        "and nothing after it ran"
    );
    assert!(manager.execution_root().exists());

    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let second = harness();
    let (result, _) = resume(&fixture, &second, &given);
    let text = message(&result.expect_err("the next process finalizes then refuses"));
    assert!(
        text.contains("already finished as `complete`") && text.contains("regenerated"),
        "{text}"
    );
    assert_eq!(report_of(&fixture).outcome, Some(RunOutcome::Complete));
    assert!(!manager.execution_root().exists());
    assert_eq!(
        finished_events(&TopologyFold::parse_log(&fixture.log_bytes()).expect("parses")).len(),
        1
    );
}
