pub(super) use std::sync::{Mutex, PoisonError};

use super::*;
pub(super) use crate::rundir::{
    COMMIT_RECORD, EVENT_LOG, HuskDisposition, MARKER, MARKER_STAGED, NoHooks as NoRunDirHooks,
    OWNER_RECORD, PLAN, Reclaimable,
};
pub(super) use crate::topology::effects::{
    EffectSiteId, HookPhase, Injection, InjectionMode, LockSite, RunDirSite, SubEffectPoint,
};

#[cfg(test)]
mod append;
#[cfg(test)]
mod containers;
#[cfg(test)]
mod errors;
#[cfg(test)]
mod fixture;
#[cfg(test)]
mod hooks;
#[cfg(test)]
mod kill_harness;
#[cfg(test)]
mod probe_doubles;
#[cfg(test)]
mod probes;
#[cfg(test)]
mod reaper;
#[cfg(test)]
mod retention;
#[cfg(test)]
mod roots;

pub(super) use self::containers::Inventory;
#[cfg(unix)]
pub(super) use self::containers::{
    CREDENTIAL_VOLUME, IMAGE_ID, IMAGE_REFERENCE, container_runtime, container_selection,
};
pub(super) use self::fixture::*;
pub(super) use self::hooks::*;
pub(super) use self::kill_harness::*;
pub(super) use self::probe_doubles::*;

#[test]
fn a_created_run_hands_itself_to_the_loop() {
    let fixture = Fixture::new("created-drivable");
    let probes = RecordingProbes::new(&crate::runner::policy::runner_policy_sha256(
        &crate::runner::policy::host_policy(),
    ));
    let refs = FakeRefs::empty();
    let mut hooks = TestHooks::new();
    let mut driver = Driver::new(&fixture, &probes, &refs);
    let started = driver
        .run(&mut hooks)
        .map_err(Refused::into_error)
        .expect("P0-P8");

    crate::workspace_manager::fixture::git(&fixture.repo, &["init", "-q", "-b", "main"]);
    let worktree =
        crate::rundir::WorktreeLock::acquire_in(&fixture.repo, &fixture.repo.join(".git"))
            .expect("the fixture's repository locks");
    let handle = started.into_handle(worktree);

    assert!(
        !handle.committed_first_line_sha256.is_empty(),
        "a created run handed the loop no committed digest"
    );

    let run = crate::engine::topology::run::TopologyRun::resumed(
        handle,
        inputs(),
        crate::engine::topology::select::Ceiling::unlimited(),
    );
    assert!(
        !run.fold().is_poisoned(),
        "the loop took over a poisoned fold from a healthy creation"
    );
    assert!(
        run.fold().started().is_some(),
        "the loop's fold has no run, so `run_started` did not survive the handover"
    );
}

#[test]
fn a_commit_record_stat_that_cannot_answer_retains_both_halves_and_releases_the_lock() {
    let fixture = Fixture::new("stat-unknown");
    let mut hooks = TestHooks::new();
    create_public_dir(&fixture.public(), &mut NoRunDirHooks).expect("the public half");
    let lock =
        RunLock::acquire_hooked(&fixture.public(), hooks.rundir()).expect("the run lock is free");
    let unanswerable = PathBuf::from(std::ffi::OsString::from("private\u{0}runs"));
    assert!(
        matches!(
            crate::rundir::commit_record_after_error(&unanswerable),
            CommitRecordPresence::Unknown(_)
        ),
        "this path no longer produces an unanswerable stat on this platform, so \
         the arm below is not the thing under test"
    );

    let mut aborted = Aborted {
        reached: Prefix::P5,
        paths: RunPaths::from_parts(fixture.public(), unanswerable.clone()),
        lock: Some(lock),
        repo_key: fixture.repo_key.clone(),
        private_root: fixture.private_root_canonical(),
        run_id: RUN_ID.to_owned(),
        root: RootClaim::NotCreated,
        error: UpstrokeError::Refused {
            message: "the step that stopped the run".to_owned(),
        },
    };
    let disposition = stat_after_error(&mut aborted, &fixture.no_root(), &mut hooks);

    let Disposition::PossiblyCommitted {
        ref locator,
        undecidable: Some(ref detail),
    } = disposition
    else {
        panic!("a stat that cannot answer is not `Absent` and is not `Present`: {disposition:?}");
    };
    assert_eq!(locator, &unanswerable);
    assert!(!detail.is_empty(), "the stat's reason was dropped");
    assert!(!disposition.removed_anything());
    assert!(!disposition.removed_the_private_half());
    for site in [RunDirSite::RemovePublicHusk, RunDirSite::RemovePrivateHusk] {
        assert!(
            !hooks.observed(EffectSiteId::RunDir(site), HookPhase::Before),
            "`RunDir.{}` ran for a run the filesystem would not answer about",
            site.name()
        );
    }
    assert!(
        fixture.public().is_dir(),
        "the public half was removed on an undecidable stat"
    );
    assert!(
        hooks.observed(EffectSiteId::Lock(LockSite::Release), HookPhase::Before),
        "the run lock was not released through `Lock.Release`, so the next \
         census would skip this husk instead of reporting it"
    );
    let sentence = disposition.describe();
    assert!(sentence.contains("could not be stat-ed"), "{sentence}");
    assert!(sentence.contains("nothing was deleted"), "{sentence}");
}

#[test]
fn the_p8_report_promises_exactly_the_resume_action_the_resume_performs() {
    let resume = crate::effects::production_code(include_str!("../recover.rs"));
    let residue = crate::effects::production_code(include_str!("../recover/residue.rs"));
    assert!(
        resume.contains("run_recovery_order"),
        "the production region of the resume module is empty, so this test \
         proves nothing"
    );
    let from = resume
        .find("pub fn run_recovery_order")
        .expect("the recovery driver is in the production region");
    let to = resume
        .find("pub fn finalize_if_finished")
        .expect("step (b)'s finalize-then-refuse follows the driver, and bounds its body");
    assert!(
        from < to,
        "the driver no longer precedes step (b)'s finalize-then-refuse"
    );
    let driver = &resume[from..to];
    let performs_it = driver.contains("ensure_recorded_integration_ref");
    assert_eq!(
        performs_it,
        residue.contains("ensure_integration_ref"),
        "the resume calls the P7/P8 step but not P8's shared body, or the other \
         way round: {performs_it}"
    );

    let sentence = Disposition::Committed {
        stale_marker: false,
    }
    .describe();
    for promise in [
        "creates the integration ref",
        "zero-old",
        "at the recorded base",
    ] {
        assert_eq!(
            sentence.contains(promise),
            performs_it,
            "the operator is promised `{promise}` and the resume calls P8's body \
             is `{performs_it}`; the two must agree: {sentence}"
        );
    }
    assert!(
        sentence.contains("integration ref"),
        "the operator is not told which step did not complete: {sentence}"
    );
}

#[test]
#[ignore = "spawned as a subprocess by kill_at_each_prefix_p0_to_p8_converges"]
fn create_kill_child() {
    let root =
        PathBuf::from(crate::util::test_ambient::env_var("UPSTROKE_TEST_KILL_DIR").expect("dir"));
    let which = crate::util::test_ambient::env_var("UPSTROKE_TEST_KILL_SITE").expect("site");
    let fixture = Fixture::at(&root);
    drive_into_the_kill(&which, &fixture);
}

#[test]
#[ignore = "spawned as a subprocess by creator_versus_census_serialized_by_worktree_lock"]
fn worktree_lock_child() {
    let root =
        PathBuf::from(crate::util::test_ambient::env_var("UPSTROKE_TEST_KILL_DIR").expect("dir"));
    let repo = root.join("repo");
    let git_dir = root.join("git-dir");
    let outcome = match crate::rundir::WorktreeLock::acquire_in(&repo, &git_dir) {
        Ok(lock) => {
            drop(lock);
            "acquired"
        }
        Err(_) => "refused",
    };
    create_private_dir(&root.join(outcome), &mut NoRunDirHooks).expect("the answer");
}

#[test]
fn an_error_after_the_log_is_created_refuses_the_run_resumably_and_the_next_creation_opens_it_again()
 {
    use crate::events::log::SyncTarget;
    use crate::topology::effects::{EntryPhase, ResourceRow};

    let site = EffectSiteId::Event(EventSite::OpenLog);
    let point = SubEffectPoint::Create;
    let mode = InjectionMode::ErrorReturn;
    assert_eq!(
        site.semantics(EntryPhase::Point { point, mode }).rows,
        vec![ResourceRow::R21]
    );
    // Bound before the fixture, so it is reclaimed after everything built in it:
    // the guard owns the fixture's tree until this witness returns or unwinds.
    let tree = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "open-log-create-error")
        .expect("a scratch tree for the fixture");
    let fixture = Fixture::at(tree.path());
    let probes = RecordingProbes::new(&host_digest());
    let refs = FakeRefs::empty();

    let mut hooks = TestHooks::new();
    hooks.arm(EventSite::OpenLog, point, mode);
    let mut driver = Driver::new(&fixture, &probes, &refs);
    let refused = driver
        .run(&mut hooks)
        .expect_err("the error after the log's creation refuses the run");
    assert_eq!(refused.reached, Prefix::P4);
    assert!(
        hooks.observed(site, HookPhase::Point { point, mode }),
        "the armed point fired"
    );
    let created = hooks
        .events
        .synced
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .any(|record| {
            record.point == point
                && record.target == SyncTarget::LogDirectory
                && record.path == fixture.public().join(EVENT_LOG)
        });
    assert!(
        created,
        "the refusal came after the log file was created and its directory synced"
    );
    assert!(
        !hooks.observed(
            EffectSiteId::Event(EventSite::AppendFirst),
            HookPhase::Before
        ) && !hooks.observed(
            EffectSiteId::RunDir(RunDirSite::StageCommitRecord),
            HookPhase::Before
        ),
        "nothing past the open ran: no commit record and no `run_started`"
    );
    assert!(
        matches!(*refused.disposition, Disposition::BothHalvesRemoved { .. }),
        "the creator reclaims the husk it can prove its own: {:?}",
        refused.disposition
    );
    let sentence = refused.into_error().to_string();
    assert!(
        sentence.contains(point.name()),
        "the refusal names the point: {sentence}"
    );
    assert!(
        crate::rundir::run_dir_names(&fixture.repo).is_empty(),
        "no run directory is left for the next command to step around"
    );

    let mut hooks = TestHooks::new();
    let mut driver = Driver::new(&fixture, &probes, &refs);
    let started = driver
        .run(&mut hooks)
        .map_err(Refused::into_error)
        .expect("the next creation converges");
    assert!(
        hooks.observed(site, HookPhase::After)
            && hooks
                .events
                .synced
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .any(|record| record.point == point && record.target == SyncTarget::LogDirectory),
        "the next open creates the log and syncs its directory again"
    );
    assert_eq!(
        crate::rundir::classify_run_dir(&fixture.public()),
        crate::rundir::RunDirClass::Committed
    );
    let (_paths, lock, log, fold, _event) = started.into_parts();
    drop(log);
    let bytes = std::fs::read(fixture.public().join(EVENT_LOG)).expect("the log");
    let events = TopologyFold::parse_log(&bytes).expect("the log parses");
    assert_eq!(
        events
            .iter()
            .map(|event| event.body.kind())
            .collect::<Vec<_>>(),
        vec!["run_started"]
    );
    let once = TopologyFold::replay(inputs(), &events).expect("the log replays");
    let twice = TopologyFold::replay(inputs(), &events).expect("the log replays again");
    assert_eq!(once.state(), twice.state(), "replay twice equal");
    assert_eq!(fold.state(), once.state(), "and equal to the live fold");
    drop(lock);
}

#[test]
#[ignore = "spawned as a subprocess by a_kill_after_p3c_leaves_a_husk_the_census_keeps_with_its_root"]
fn create_root_kill_child() {
    let root =
        PathBuf::from(crate::util::test_ambient::env_var("UPSTROKE_TEST_KILL_DIR").expect("dir"));
    let fixture = Fixture::at(&root);
    let real = RealRoot {
        manager: fixture.manager(),
        twist: Twist::None,
    };
    let mut probes = RecordingProbes::new(&host_digest());
    probes.kill_shell = true;
    let refs = FakeRefs::empty();
    let mut hooks = TestHooks::new();
    let mut driver = Driver::new(&fixture, &probes, &refs);
    driver.root = Some(&real);
    let _ = driver.run(&mut hooks);
    panic!("the creation driver returned past the kill armed in the shell probe");
}
