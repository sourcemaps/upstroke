use super::*;

#[test]
fn a_leaked_probe_registration_is_reported_by_the_append_error() {
    let fixture = Fixture::new("append-leak");
    let probes = RecordingProbes::new(&host_digest());
    let refs = FakeRefs::empty();
    let mut hooks = TestHooks::new();
    hooks.arm(
        EventSite::AppendFirst,
        SubEffectPoint::Written,
        InjectionMode::ErrorReturn,
    );
    let mut driver = Driver::new(&fixture, &probes, &refs);
    driver.leak_into_the_pair();
    let refused = driver
        .run(&mut hooks)
        .expect_err("the append returned an error");

    assert!(
        !driver
            .ledger
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .balances(),
        "the fixture settled its registration, so there is no leak to report"
    );
    let text = format!("{}", refused.error);
    assert!(
        text.contains("still holds a registered invocation"),
        "the refusal did not report the leaked registration, so the balance was \
         checked against some pair other than the one creation granted: {text}"
    );
}

#[test]
fn the_append_error_balance_reads_the_ledger_the_probes_used() {
    let fixture = Fixture::new("append-balance");
    let source = OneSource::default();
    let probes = RunnerProbes {
        shell: crate::gates::ShellKind::Sh,
        workspace: fixture.repo.clone(),
        adapters: &source,
        policy_digest: host_digest(),
        probed: Default::default(),
        pools: Vec::new(),
    };
    let refs = FakeRefs::empty();
    let mut hooks = TestHooks::new();
    hooks.arm(
        EventSite::AppendFirst,
        SubEffectPoint::Written,
        InjectionMode::ErrorReturn,
    );
    let mut driver = Driver::new(&fixture, &probes, &refs);
    let refused = driver
        .run(&mut hooks)
        .expect_err("the append returned an error");
    assert_eq!(
        refused.reached,
        Prefix::P5b,
        "the creation stopped before the append whose error this test arms: {}",
        refused.error
    );

    let executed = driver.execution.requests().len();
    let ledger = driver.ledger.lock().unwrap_or_else(PoisonError::into_inner);
    assert!(
        executed > 1,
        "P4 ran {executed} process(es); the shell probe and one agent probe are two, and a \
         single one cannot tell the two boundaries apart"
    );
    assert_eq!(
        ledger.completed(),
        executed,
        "the run's Runner executed {executed} process(es) and the granted pair settled {}; \
         a probe registered into a pair this balance does not read",
        ledger.completed()
    );
    assert!(
        ledger.balances(),
        "the probes' ledger does not balance, so the refusal's claim is false: {:?}",
        ledger.running()
    );
    drop(ledger);

    let text = format!("{}", refused.error);
    assert!(
        !text.contains("still holds a registered invocation"),
        "the refusal reports a leaked registration for a run whose ledger balances: {text}"
    );
}

#[test]
fn append_first_error_after_partial_write_reopens_truncates_and_reports_not_committed_without_deletion()
 {
    let fixture = Fixture::new("append-partial");
    let probes = RecordingProbes::new(&host_digest());
    let refs = FakeRefs::empty();
    let mut hooks = TestHooks::new();
    hooks.arm(
        EventSite::AppendFirst,
        SubEffectPoint::Written,
        InjectionMode::ErrorReturn,
    );
    let mut driver = Driver::new(&fixture, &probes, &refs);
    let refused = driver
        .run(&mut hooks)
        .expect_err("the append returned an error");

    assert!(
        matches!(
            *refused.disposition,
            Disposition::RetainedPossiblyCommittedHusk { .. }
        ),
        "{:?}",
        refused.disposition
    );
    assert!(!refused.disposition.removed_anything());
    assert!(fixture.private().is_dir(), "the private half was deleted");
    assert!(fixture.public().is_dir(), "the public half was deleted");
    let log = std::fs::read(fixture.public().join(EVENT_LOG)).expect("the log is readable");
    assert!(
        log.is_empty(),
        "the torn first line was not truncated by the reopen: {} byte(s)",
        log.len()
    );
    assert!(
        !driver.warnings.is_empty(),
        "the torn tail was truncated without a warning"
    );
    assert!(
        fixture.public().join(MARKER).is_file(),
        "the marker must still be present: nothing on this path is removed"
    );
}

#[test]
fn append_first_flush_error_after_full_line_reports_by_replay_without_retry() {
    let fixture = Fixture::new("append-flush");
    let probes = RecordingProbes::new(&host_digest());
    let refs = FakeRefs::empty();
    let mut hooks = TestHooks::new();
    hooks.arm(
        EventSite::AppendFirst,
        SubEffectPoint::WrittenFull,
        InjectionMode::ErrorReturn,
    );
    let mut driver = Driver::new(&fixture, &probes, &refs);
    let refused = driver
        .run(&mut hooks)
        .expect_err("the flush returned an error");

    assert!(
        matches!(
            *refused.disposition,
            Disposition::Committed { stale_marker: true }
        ),
        "P7 has not run, so the marker this run publishes is still there: {:?}",
        refused.disposition
    );
    assert!(
        fixture.public().join(MARKER).is_file(),
        "the disposition claims a stale marker the tree does not have"
    );
    assert!(!refused.disposition.removed_anything());
    let log = std::fs::read(fixture.public().join(EVENT_LOG)).expect("the log is readable");
    assert_eq!(
        log.iter().filter(|byte| **byte == b'\n').count(),
        1,
        "the append was retried: the log holds more than one committed line"
    );
    assert_eq!(
        crate::rundir::classify_run_dir(&fixture.public()),
        crate::rundir::RunDirClass::Committed,
        "the line the barrier proved is a valid committed `run_started`"
    );
    assert_replays_twice_to_the_next_open(&fixture);
}

#[test]
fn append_first_sync_error_reports_by_replay_and_never_deletes() {
    let fixture = Fixture::new("append-sync");
    let probes = RecordingProbes::new(&host_digest());
    let refs = FakeRefs::empty();
    let mut hooks = TestHooks::new();
    hooks.arm(
        EventSite::AppendFirst,
        SubEffectPoint::Synced,
        InjectionMode::ErrorReturn,
    );
    let mut driver = Driver::new(&fixture, &probes, &refs);
    let refused = driver
        .run(&mut hooks)
        .expect_err("the sync returned an error");

    assert!(
        matches!(
            *refused.disposition,
            Disposition::Committed { stale_marker: true }
        ),
        "P7 has not run, so the marker this run publishes is still there: {:?}",
        refused.disposition
    );
    assert!(
        fixture.public().join(MARKER).is_file(),
        "the disposition claims a stale marker the tree does not have"
    );
    assert!(fixture.private().join(COMMIT_RECORD).is_file());
    assert!(fixture.private().is_dir());
    assert!(fixture.public().is_dir());
    assert!(
        !hooks.observed(
            EffectSiteId::RunDir(RunDirSite::RemovePrivateHusk),
            HookPhase::Before
        ) && !hooks.observed(
            EffectSiteId::RunDir(RunDirSite::RemovePublicHusk),
            HookPhase::Before
        ),
        "a removal funnel was entered on the append-error path"
    );
    assert_replays_twice_to_the_next_open(&fixture);
}

#[test]
fn append_first_error_with_failed_prefix_sync_reports_undetermined_and_never_deletes() {
    let fixture = Fixture::new("append-barrier");
    let probes = RecordingProbes::new(&host_digest());
    let refs = FakeRefs::empty();
    let mut hooks = TestHooks::new();
    hooks.arm(
        EventSite::AppendFirst,
        SubEffectPoint::Written,
        InjectionMode::ErrorReturn,
    );
    hooks.faults().arm_point_after(
        EventSite::OpenLog,
        SubEffectPoint::SyncPrefix,
        InjectionMode::ErrorReturn,
        1,
    );
    let mut driver = Driver::new(&fixture, &probes, &refs);
    let refused = driver
        .run(&mut hooks)
        .expect_err("the append returned an error");

    match &*refused.disposition {
        Disposition::Undetermined { step, .. } => {
            assert_eq!(*step, Some(BarrierStep::SyncPrefix));
        }
        other => panic!("{other:?}"),
    }
    assert!(!refused.disposition.removed_anything());
    assert!(fixture.private().is_dir());
    assert!(fixture.public().is_dir());
    assert!(
        refused.into_error().to_string().contains("undetermined"),
        "the operator is not told the outcome is undetermined"
    );
}

#[test]
fn foreign_integration_ref_refused() {
    let fixture = Fixture::new("ref-foreign");
    let probes = RecordingProbes::new(&host_digest());
    let refs = FakeRefs::at(OTHER_SHA);
    let mut hooks = TestHooks::new();
    let mut driver = Driver::new(&fixture, &probes, &refs);
    let refused = driver.run(&mut hooks).expect_err("a foreign ref refuses");
    assert_eq!(refused.reached, Prefix::P7);
    assert!(
        matches!(
            *refused.disposition,
            Disposition::Committed {
                stale_marker: false
            }
        ),
        "P7 returned before P8 ran, so there is no stale marker for a resume to \
         repair: {:?}",
        refused.disposition
    );
    assert!(
        !fixture.public().join(MARKER).exists(),
        "P7 removed the marker, and the disposition has to say so"
    );
    assert!(
        !refused.disposition.describe().contains("stale marker"),
        "the operator is promised a marker repair that has nothing to repair: {}",
        refused.disposition.describe()
    );
    assert!(refs.created().is_empty(), "the foreign ref was overwritten");
    assert_eq!(
        crate::rundir::classify_run_dir(&fixture.public()),
        crate::rundir::RunDirClass::Committed,
        "the run exists: O15 puts the ref after `run_started`"
    );
    assert!(fixture.private().is_dir(), "nothing is deleted at P8");
    let sentence = refused.into_error().to_string();
    assert!(sentence.contains(OTHER_SHA), "{sentence}");

    let fixture = Fixture::new("ref-checkedout");
    let probes = RecordingProbes::new(&host_digest());
    let refs = FakeRefs {
        publishable: false,
        ..FakeRefs::empty()
    };
    let mut hooks = TestHooks::new();
    let mut driver = Driver::new(&fixture, &probes, &refs);
    let refused = driver
        .run(&mut hooks)
        .expect_err("a checked-out ref refuses");
    assert!(
        matches!(
            *refused.disposition,
            Disposition::Committed {
                stale_marker: false
            }
        ),
        "{:?}",
        refused.disposition
    );
    assert!(!fixture.public().join(MARKER).exists());
    assert!(refs.created().is_empty());
}

#[test]
fn p7_error_leaves_run_started_durable_with_no_integration_ref() {
    let fixture = Fixture::new("ref-recovery");
    let probes = RecordingProbes::new(&host_digest());
    let refs = FakeRefs::empty();
    let mut hooks = TestHooks::new();
    hooks.faults().arm_phase(
        EffectSiteId::RunDir(RunDirSite::RemoveMarker),
        HookPhase::Before,
        Injection::Error,
    );
    let mut driver = Driver::new(&fixture, &probes, &refs);
    let refused = driver.run(&mut hooks).expect_err("P7 was made to fail");
    assert_eq!(refused.reached, Prefix::P6);
    assert!(
        matches!(
            *refused.disposition,
            Disposition::Committed { stale_marker: true }
        ),
        "P7 did not run, so its `.creating` is still there: {:?}",
        refused.disposition
    );
    assert!(
        fixture.public().join(MARKER).exists(),
        "the marker P7 was removing is what a resume repairs at step (a1)"
    );
    assert!(
        refs.created().is_empty(),
        "no ref exists after a kill before P8"
    );
    assert_eq!(
        refs.at
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone(),
        None,
        "and nothing else put one there either"
    );
}

#[test]
fn committed_run_with_stale_marker_listed_and_repaired_by_resume() {
    let fixture = Fixture::new("stale-marker");
    let probes = RecordingProbes::new(&host_digest());
    let refs = FakeRefs::empty();
    let mut hooks = TestHooks::new();
    hooks.faults().arm_phase(
        EffectSiteId::RunDir(RunDirSite::RemoveMarker),
        HookPhase::Before,
        Injection::Error,
    );
    let mut driver = Driver::new(&fixture, &probes, &refs);
    let refused = driver.run(&mut hooks).expect_err("P7 was made to fail");
    assert!(
        matches!(
            *refused.disposition,
            Disposition::Committed { stale_marker: true }
        ),
        "{:?}",
        refused.disposition
    );
    assert!(
        refused.disposition.describe().contains("stale marker"),
        "the operator is not told what the resume repairs: {}",
        refused.disposition.describe()
    );

    assert!(
        fixture.public().join(MARKER).is_file(),
        "the marker is what makes this the stale-marker shape"
    );
    assert_eq!(
        crate::rundir::classify_run_dir(&fixture.public()),
        crate::rundir::RunDirClass::Committed
    );
    assert_eq!(
        crate::rundir::list_runs(&fixture.repo),
        vec![RUN_ID.to_owned()],
        "a reader must not hide a committed run because of a marker"
    );

    hooks.faults().disarm();
    remove_marker(&fixture.public(), hooks.rundir()).expect("the marker is removable");
    assert!(!fixture.public().join(MARKER).exists());
    assert!(!fixture.public().join(MARKER_STAGED).exists());
    assert_eq!(
        crate::rundir::classify_run_dir(&fixture.public()),
        crate::rundir::RunDirClass::Committed
    );
    assert_eq!(
        crate::rundir::list_runs(&fixture.repo),
        vec![RUN_ID.to_owned()]
    );
}

#[test]
fn torn_first_line_without_commit_record_reclaimed_and_with_commit_record_retained() {
    let fixture = Fixture::new("torn-norecord");
    let mut hooks = TestHooks::new();
    plant_husk_with_a_torn_first_line(&fixture, false, &mut hooks);
    assert_eq!(
        crate::rundir::classify_run_dir(&fixture.public()),
        crate::rundir::RunDirClass::Husk,
        "a torn first line is not a committed run"
    );
    let husk = fixture.husk();
    assert!(
        matches!(
            husk.disposition,
            HuskDisposition::Unstarted(Reclaimable::BothHalves)
        ),
        "{:?}",
        husk.disposition
    );

    let fixture = Fixture::new("torn-record");
    let mut hooks = TestHooks::new();
    plant_husk_with_a_torn_first_line(&fixture, true, &mut hooks);
    assert_eq!(
        crate::rundir::classify_run_dir(&fixture.public()),
        crate::rundir::RunDirClass::Husk,
        "a torn first line is not distinguishable from a truncated committed log"
    );
    let husk = fixture.husk();
    assert!(
        matches!(
            husk.disposition,
            HuskDisposition::Retained(RetainReason::PossiblyCommitted)
        ),
        "{:?}",
        husk.disposition
    );

    let fixture = Fixture::new("torn-kill");
    let code = spawn_and_wait(
        "engine::topology::create::tests::create_kill_child",
        &fixture.root,
        "p5btorn",
        60,
    );
    assert_ne!(code, Some(0), "the child must have died");
    let bytes = std::fs::read(fixture.public().join(EVENT_LOG)).expect("the log exists");
    assert!(
        !bytes.is_empty() && bytes.last() != Some(&b'\n'),
        "the kill did not leave a torn first line: {} byte(s)",
        bytes.len()
    );
    assert_eq!(
        crate::rundir::classify_run_dir(&fixture.public()),
        crate::rundir::RunDirClass::Husk
    );
    assert!(
        matches!(
            fixture.husk().disposition,
            HuskDisposition::Retained(RetainReason::PossiblyCommitted)
        ),
        "a torn first line past the commit record is not distinguishable from a truncated \
         committed log, and is retained"
    );
}

#[test]
fn kill_at_each_prefix_p0_to_p8_converges() {
    for (ordinal, (which, prefix)) in KILL_PREFIXES.iter().enumerate() {
        let fixture = Fixture::new(&format!("kill-{which}"));
        let code = spawn_and_wait(
            "engine::topology::create::tests::create_kill_child",
            &fixture.root,
            which,
            u32::try_from(ordinal).expect("a small ordinal"),
        );
        assert_ne!(code, Some(0), "`{which}`: the child must have died");

        let public = fixture.public();
        assert!(
            public.is_dir(),
            "`{which}`: no run directory exists, so the answers below are the \
             answers for an empty tree rather than for this prefix"
        );
        match prefix {
            Prefix::P6 | Prefix::P7 | Prefix::P8 => {
                assert_eq!(
                    crate::rundir::classify_run_dir(&public),
                    crate::rundir::RunDirClass::Committed,
                    "`{which}`: a run killed from P6 on exists"
                );
                assert_eq!(
                    public.join(MARKER).is_file(),
                    *prefix == Prefix::P6,
                    "`{which}`: the marker is present at P6 and gone from P7"
                );
                assert_eq!(
                    crate::rundir::list_runs(&fixture.repo),
                    vec![RUN_ID.to_owned()],
                    "`{which}`: a reader must return it, marker or no marker"
                );
            }
            _ => {
                assert_eq!(
                    crate::rundir::classify_run_dir(&public),
                    crate::rundir::RunDirClass::Husk,
                    "`{which}`: nothing before P6 is a committed run"
                );
                let husk = fixture.husk();
                let expected = expected_disposition(*prefix);
                assert_eq!(
                    describe_disposition(&husk.disposition),
                    expected,
                    "`{which}`: the census does not converge on ST-19's answer ({:?})",
                    husk.disposition
                );
            }
        }
    }
}

#[test]
fn kill_between_commit_record_and_run_started_retained_as_possibly_committed() {
    let fixture = Fixture::new("kill-boundary");
    let code = spawn_and_wait(
        "engine::topology::create::tests::create_kill_child",
        &fixture.root,
        "p5b",
        90,
    );
    assert_ne!(code, Some(0), "the child must have died");

    assert!(
        fixture.private().join(COMMIT_RECORD).is_file(),
        "the commit record is what makes this the P5b prefix"
    );
    let log = std::fs::read(fixture.public().join(EVENT_LOG)).expect("the log exists");
    assert!(
        log.is_empty(),
        "nothing was appended: {} byte(s)",
        log.len()
    );
    assert_eq!(
        crate::rundir::classify_run_dir(&fixture.public()),
        crate::rundir::RunDirClass::Husk
    );
    let husk = fixture.husk();
    assert!(
        matches!(
            husk.disposition,
            HuskDisposition::Retained(RetainReason::PossiblyCommitted)
        ),
        "{:?}",
        husk.disposition
    );
    assert!(
        husk.disposition.describe().contains("possibly committed"),
        "{}",
        husk.disposition.describe()
    );
}

#[test]
fn creator_versus_census_serialized_by_worktree_lock() {
    let fixture = Fixture::new("worktree-lock");
    let git_dir = fixture.root.join("git-dir");
    create_private_dir(&git_dir, &mut NoRunDirHooks).expect("a git dir to lock in");

    let code = spawn_and_wait(
        "engine::topology::create::tests::worktree_lock_child",
        &fixture.root,
        "free",
        80,
    );
    assert_eq!(code, Some(0), "the child ran");
    assert!(
        fixture.root.join("acquired").is_dir(),
        "an unheld worktree lock must be acquirable, or the test below proves nothing"
    );
    assert!(!fixture.root.join("refused").exists());

    let held = crate::rundir::WorktreeLock::acquire_in(&fixture.repo, &git_dir)
        .expect("the creator takes the worktree lock");
    let fixture2 = Fixture::new("worktree-lock-2");
    create_private_dir(&fixture2.root.join("repo"), &mut NoRunDirHooks).expect("repo");
    let child_root = fixture.root.join("second");
    create_private_dir(&child_root.join("repo"), &mut NoRunDirHooks).expect("repo");
    let link = fixture.root.join("git-dir");
    assert!(link.is_dir());
    let code = spawn_and_wait(
        "engine::topology::create::tests::worktree_lock_child",
        &fixture.root,
        "held",
        81,
    );
    assert_eq!(code, Some(0), "the child ran");
    assert!(
        fixture.root.join("refused").is_dir(),
        "a second write command in the same worktree was not refused"
    );
    drop(held);
}

#[test]
fn image_absent_refused_before_any_lock_no_lock_file_created() {
    let fixture = Fixture::new("image-absent");
    let git_dir = fixture.root.join("git-dir");
    create_private_dir(&git_dir, &mut NoRunDirHooks).expect("a git dir");
    let lock_file = git_dir.join("upstroke-worktree.lock");
    let selection = crate::config::RunnerSelection {
        kind: crate::topology::events::RunnerKind::Container,
        image: Some("ghcr.io/upstroke/absent:9".to_owned()),
        credential_volumes: std::collections::BTreeMap::new(),
        mounts: Vec::new(),
        from_config: true,
    };

    let refused = write_command_start(&fixture, &selection, &git_dir, &Inventory::reachable())
        .expect_err("an absent image reference refuses");
    assert!(
        refused.to_string().contains("absent:9"),
        "the refusal does not name the image: {refused}"
    );
    assert!(
        !lock_file.exists(),
        "the R25 worktree lock file was created by a command that refused before any lock"
    );
    assert!(
        !crate::rundir::runs_root(&fixture.repo).exists(),
        "a run directory was created by a command that refused before any lock"
    );

    let present =
        Inventory::reachable().with_image("ghcr.io/upstroke/absent:9", "sha256:abc", None);
    let lock =
        write_command_start(&fixture, &selection, &git_dir, &present).expect("the image is there");
    assert!(
        lock_file.is_file(),
        "the same sequence with the image present must create the R25 lock file"
    );
    drop(lock);
}
