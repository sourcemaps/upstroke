use super::*;

#[test]
fn the_deletion_boundary_falls_between_p5_and_p5b() {
    assert_eq!(
        Prefix::ALL.len(),
        15,
        "a prefix was added to the sequence and not to its closed set"
    );
    let mut names: Vec<&str> = Prefix::ALL.iter().map(|prefix| prefix.name()).collect();
    let before = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), before, "two prefixes share a name: {names:?}");

    for prefix in Prefix::ALL {
        assert_eq!(
            prefix.is_past_the_deletion_boundary(),
            matches!(prefix, Prefix::P5b | Prefix::P6 | Prefix::P7 | Prefix::P8),
            "`{}` is on the wrong side of the deletion boundary",
            prefix.name()
        );
    }
    assert!(!Prefix::P5.is_past_the_deletion_boundary());
    assert!(Prefix::P5b.is_past_the_deletion_boundary());

    let removed = Disposition::BothHalvesRemoved {
        private: PathBuf::from("/private/runs/x"),
    };
    assert!(removed.removed_anything() && removed.removed_the_private_half());
    assert!(removed.may_have_removed_the_private_half());
    let public_only = Disposition::PublicHalfRemoved(UnboundShape::Bare);
    assert!(public_only.removed_anything() && !public_only.removed_the_private_half());
    assert!(
        !public_only.may_have_removed_the_private_half(),
        "nothing private existed by ordering on this arm"
    );

    let failed = Disposition::PrivateHalfRemovalFailed {
        private: PathBuf::from("/private/runs/x"),
        public: PathBuf::from("/repo/.upstroke/runs/x"),
        detail: "permission denied".to_owned(),
    };
    assert!(
        !failed.removed_anything(),
        "a removal that returned an error claims a reclaim completed"
    );
    assert!(
        !failed.removed_the_private_half(),
        "a failed removal may not report the private half as reclaimed"
    );
    assert!(
        failed.may_have_removed_the_private_half(),
        "a failed removal may not report the tree as untouched"
    );

    let answers = |disposition: &Disposition| {
        (
            disposition.removed_anything(),
            disposition.removed_the_private_half(),
            disposition.may_have_removed_the_private_half(),
        )
    };
    assert_ne!(
        answers(&failed),
        answers(&public_only),
        "a caller reading the predicates cannot tell the public half went from \
         the public half being deliberately kept"
    );
    assert_eq!(
        (failed.removed_anything(), failed.removed_the_private_half()),
        (
            Disposition::Retained {
                reason: RetainReason::OwnerRecordMissing,
                locator: PathBuf::from("/private/runs/x"),
            }
            .removed_anything(),
            Disposition::Retained {
                reason: RetainReason::OwnerRecordMissing,
                locator: PathBuf::from("/private/runs/x"),
            }
            .removed_the_private_half(),
        ),
        "the two alethic predicates alone cannot tell a failed removal from a \
         retention, which is why the epistemic one exists"
    );

    let stale = Disposition::Committed { stale_marker: true };
    let repaired = Disposition::Committed {
        stale_marker: false,
    };
    assert!(
        stale.describe().contains("stale marker"),
        "{}",
        stale.describe()
    );
    assert!(
        !repaired.describe().contains("stale marker"),
        "P8's refusal promises a marker repair with no marker to repair: {}",
        repaired.describe()
    );
    assert_ne!(stale.describe(), repaired.describe());

    for kept in [
        Disposition::NothingCreated,
        Disposition::Retained {
            reason: RetainReason::OwnerRecordMissing,
            locator: PathBuf::from("/private/runs/x"),
        },
        Disposition::PossiblyCommitted {
            locator: PathBuf::from("/private/runs/x"),
            undecidable: None,
        },
        Disposition::PossiblyCommitted {
            locator: PathBuf::from("/private/runs/x"),
            undecidable: Some("the filesystem would not say".to_owned()),
        },
        stale,
        repaired,
        Disposition::RetainedPossiblyCommittedHusk {
            locator: PathBuf::from("/private/runs/x"),
        },
        Disposition::Undetermined {
            step: Some(BarrierStep::SyncPrefix),
            detail: "the prefix could not be synced".to_owned(),
        },
    ] {
        assert!(
            !kept.removed_anything() && !kept.removed_the_private_half(),
            "{kept:?} claims to have removed something"
        );
        assert!(
            !kept.may_have_removed_the_private_half(),
            "{kept:?} left the tree untouched and will not say so"
        );
        assert!(!kept.describe().is_empty());
    }
}

#[test]
fn a_kill_after_the_first_line_is_synced_leaves_a_committed_run_whose_next_census_repairs_its_marker()
 {
    use crate::engine::topology::startup::{CensusInputs, RunDirOutcome, census_run_dirs};
    use crate::topology::effects::{EntryPhase, ResourceRow};

    let site = EffectSiteId::Event(EventSite::AppendFirst);
    let point = SubEffectPoint::Synced;
    let mode = InjectionMode::Kill;
    assert_eq!(
        site.semantics(EntryPhase::Point { point, mode }).rows,
        vec![ResourceRow::R21]
    );
    // Bound before the fixture, so it is reclaimed after everything built in it:
    // the guard owns the fixture's tree until this witness returns or unwinds.
    let tree = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "kill-p6-synced")
        .expect("a scratch tree for the fixture");
    let fixture = Fixture::at(tree.path());
    kill_the_creation(&fixture.root, "p6synced");

    let path = fixture.public().join(EVENT_LOG);
    let bytes = std::fs::read(&path).expect("the log exists");
    let events = TopologyFold::parse_log(&bytes).expect("the log parses");
    assert_eq!(
        events
            .iter()
            .map(|event| event.body.kind())
            .collect::<Vec<_>>(),
        vec!["run_started"],
        "the first line was written and synced, and nothing after it"
    );
    assert!(
        fixture.public().join(MARKER).is_file(),
        "P7 never ran, so the marker stands"
    );
    let commit: CommitRecord = serde_json::from_str(
        &std::fs::read_to_string(fixture.private().join(COMMIT_RECORD))
            .expect("the commit record is published"),
    )
    .expect("the commit record parses");
    assert_eq!(
        crate::rundir::classify_run_dir(&fixture.public()),
        crate::rundir::RunDirClass::Committed
    );

    let mut hooks = TestHooks::new();
    let mut warnings = Vec::new();
    let stable = establish_stable_prefix(
        &path,
        inputs(),
        Some(&commit.run_started_sha256),
        &mut warnings,
        hooks.events(),
    )
    .expect("the next open converges the synced line through the barrier");
    assert_eq!(
        stable.bytes(),
        bytes.as_slice(),
        "the stable prefix is the synced line"
    );
    assert_eq!(stable.events(), events.as_slice());
    assert!(
        fixture.public().join(MARKER).is_file(),
        "the barrier acts on nothing derived from the log"
    );
    let runtime = crate::runner::container::FakeRuntime::new(
        crate::runner::container::runtime::ContainerTrace::default(),
    );
    let liveness = crate::runner::container::FakeOwnerLiveness::new();
    let view = crate::runner::container::DisposableDirView::new(
        crate::runner::container::runtime::ContainerTrace::default(),
    );
    let report = census_run_dirs(
        hooks.rundir(),
        &CensusInputs {
            repo_root: &fixture.repo,
            repo_key: &fixture.repo_key,
            authorized_root: &fixture.private_root,
            incarnation: "01KZTINCB0CREATE0000000002",
            runtime: &runtime,
            liveness: &liveness,
            view: &view,
        },
        None,
    )
    .expect("the census runs");
    assert!(
        matches!(
            report.of(RUN_ID).map(|entry| &entry.outcome),
            Some(RunDirOutcome::RepairedStaleMarker)
        ),
        "the next census repairs the committed run's stale marker: {report:?}"
    );
    assert!(
        hooks.observed(
            EffectSiteId::RunDir(RunDirSite::RemoveMarker),
            HookPhase::After
        ),
        "through `RunDir.RemoveMarker`"
    );
    assert!(
        !fixture.public().join(MARKER).exists() && !fixture.public().join(MARKER_STAGED).exists()
    );
    assert_eq!(
        crate::rundir::classify_run_dir(&fixture.public()),
        crate::rundir::RunDirClass::Committed
    );
    assert_eq!(
        crate::rundir::list_runs(&fixture.repo),
        vec![RUN_ID.to_owned()]
    );
    assert_eq!(
        std::fs::read(&path).expect("the log"),
        bytes,
        "the repair leaves the committed line as it was"
    );
    let once = TopologyFold::replay(inputs(), &events).expect("the log replays");
    let twice = TopologyFold::replay(inputs(), &events).expect("the log replays again");
    assert_eq!(once.state(), twice.state(), "replay twice equal");
    assert_eq!(
        stable.fold().state(),
        once.state(),
        "and equal to the barrier's fold"
    );
}

#[test]
fn a_kill_while_the_first_line_is_written_leaves_a_retained_husk_whose_next_open_truncates_it() {
    use crate::engine::topology::startup::RunDirOutcome;

    // Bound before the fixture, so it is reclaimed after everything built in it:
    // the guard owns the fixture's tree until this witness returns or unwinds.
    let tree =
        crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "kill-p5b-torn-recovered")
            .expect("a scratch tree for the fixture");
    let fixture = Fixture::at(tree.path());
    kill_the_creation(&fixture.root, "p5btorn");
    let path = fixture.public().join(EVENT_LOG);
    let torn = std::fs::read(&path).expect("the log exists");
    assert!(
        !torn.is_empty() && torn.last() != Some(&b'\n'),
        "the kill left a torn first line: {} byte(s)",
        torn.len()
    );
    let commit: CommitRecord = serde_json::from_str(
        &std::fs::read_to_string(fixture.private().join(COMMIT_RECORD))
            .expect("the commit record is published"),
    )
    .expect("the commit record parses");

    let mut hooks = TestHooks::new();
    let report = census_of(&fixture, &mut hooks);
    assert!(
        matches!(
            report.of(RUN_ID).map(|entry| &entry.outcome),
            Some(RunDirOutcome::Retained(RetainReason::PossiblyCommitted))
        ),
        "a torn first line past the commit record is retained possibly committed: {report:?}"
    );
    assert_eq!(
        std::fs::read(&path).expect("the log"),
        torn,
        "the census removes nothing, the torn line included"
    );
    assert!(
        fixture.private().join(COMMIT_RECORD).is_file() && fixture.public().join(MARKER).is_file(),
        "and neither half"
    );

    let mut warnings = Vec::new();
    let refused = establish_stable_prefix(
        &path,
        inputs(),
        Some(&commit.run_started_sha256),
        &mut warnings,
        hooks.events(),
    )
    .map(|_| ())
    .expect_err("the commit record names a first line the proven prefix does not hold");
    assert_eq!(refused.step, BarrierStep::ProvePrefixStable, "{refused}");
    assert!(
        refused.detail.contains("has no committed first line"),
        "{refused}"
    );
    assert_eq!(
        warnings.len(),
        1,
        "the next open truncated the torn line and said so: {warnings:?}"
    );
    let truncated = std::fs::read(&path).expect("the log");
    assert!(truncated.is_empty(), "nothing committed is left in the log");
    assert!(
        TopologyFold::parse_log(&truncated)
            .expect("an empty log parses")
            .is_empty(),
        "and it holds no event to replay"
    );

    let report = census_of(&fixture, &mut hooks);
    assert!(
        matches!(
            report.of(RUN_ID).map(|entry| &entry.outcome),
            Some(RunDirOutcome::Retained(RetainReason::PossiblyCommitted))
        ),
        "the husk is still retained possibly committed after the open: {report:?}"
    );
}

#[test]
fn a_kill_after_the_plan_is_written_leaves_a_husk_the_next_census_reclaims_private_half_first() {
    use crate::engine::topology::startup::RunDirOutcome;

    let tree = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "kill-p4-plan-written")
        .expect("a scratch tree for the fixture");
    let fixture = Fixture::at(tree.path());
    kill_the_creation(&fixture.root, "p4plan");

    let public = fixture.public();
    let private = fixture.private();
    let mut left_in_public = vec![MARKER.to_owned(), PLAN.to_owned(), "run.lock".to_owned()];
    if cfg!(unix) {
        left_in_public.push("cleanup.lock".to_owned());
    }
    left_in_public.sort();
    assert_eq!(
        names_in(&public),
        left_in_public,
        "the marker, the lock files P2 took and the plan, and no log: P5's open never ran"
    );
    assert_eq!(
        std::fs::read(public.join(PLAN)).expect("the plan was written"),
        normalized_plan(),
        "the kill came after the plan's bytes were written"
    );
    let mut left_in_private = vec![
        OWNER_RECORD.to_owned(),
        "transcripts".to_owned(),
        "reviews".to_owned(),
        "settings".to_owned(),
        "gates".to_owned(),
        "gate-worktrees".to_owned(),
    ];
    left_in_private.sort();
    assert_eq!(
        names_in(&private),
        left_in_private,
        "the owner record and the private skeleton, and no commit record"
    );
    assert!(
        !crate::rundir::is_running(&public),
        "the death released the run lock, and its file stands unheld"
    );
    assert_eq!(
        crate::rundir::classify_run_dir(&public),
        crate::rundir::RunDirClass::Husk
    );

    let mut hooks = TestHooks::new();
    let report = census_of(&fixture, &mut hooks);
    assert!(
        matches!(
            report.of(RUN_ID).map(|entry| &entry.outcome),
            Some(RunDirOutcome::ReclaimedBothHalves)
        ),
        "the next census proves the husk its creator's and reclaims both halves: {report:?}"
    );
    let removals = [
        EffectSiteId::RunDir(RunDirSite::RemovePrivateHusk),
        EffectSiteId::RunDir(RunDirSite::RemovePublicHusk),
    ];
    assert_eq!(
        hooks.first_execution_order(&removals),
        removals,
        "the private half first, through the proof-token funnel, then the public directory"
    );
    assert!(
        removals
            .iter()
            .all(|site| hooks.observed(*site, HookPhase::After)),
        "and both removals completed"
    );
    assert!(
        std::fs::symlink_metadata(&private).is_err() && std::fs::symlink_metadata(&public).is_err(),
        "both halves are gone, the plan and the released lock with the public one"
    );
    assert!(
        crate::rundir::run_dir_names(&fixture.repo).is_empty(),
        "no run directory is left for the next command to step around"
    );
}

#[test]
fn p3c_claims_the_execution_root_after_the_owner_record_and_the_record_carries_its_case_policy() {
    let fixture = Fixture::new("p3c-claim");
    let root = RealRoot {
        manager: fixture.manager(),
        twist: Twist::None,
    };
    let (outcome, hooks) = run_over(&fixture, &root, false);
    let started = outcome.expect("the run is created");
    let path = root.manager.execution_root();
    assert!(
        scaffolding_only(path),
        "the claim made the root and its scaffolding"
    );
    let of_interest = [
        EffectSiteId::RunDir(RunDirSite::PublishMarker),
        EffectSiteId::RunDir(RunDirSite::PublishOwnerRecord),
        EffectSiteId::Worktree(crate::topology::effects::WorktreeSite::CreateExecutionRoot),
        EffectSiteId::RunDir(RunDirSite::WritePlan),
        EffectSiteId::RunDir(RunDirSite::PublishCommitRecord),
    ];
    assert_eq!(
        hooks.first_execution_order(&of_interest),
        of_interest.to_vec(),
        "R18 is claimed after the marker that locates the run and the owner record that \
         authenticates it, and before the plan and the commit record"
    );
    let observed = std::fs::symlink_metadata(path.join("TASKS")).is_ok();
    assert_eq!(
        started.run_started().path_policy.case_fold,
        observed,
        "the committed record carries the case policy the created root shows"
    );

    let fixture = Fixture::new("p3c-folding");
    let root = RealRoot {
        manager: fixture.manager(),
        twist: Twist::Folding,
    };
    let (outcome, _) = run_over(&fixture, &root, false);
    assert!(
        outcome
            .expect("the run is created")
            .run_started()
            .path_policy
            .case_fold,
        "P5b stamps P3c's observation over whatever the caller's record held"
    );
}

#[test]
fn a_refusal_after_p3c_settles_the_claimed_root_before_either_half() {
    let fixture = Fixture::new("p3c-p4-refused");
    let root = RealRoot {
        manager: fixture.manager(),
        twist: Twist::None,
    };
    let (outcome, hooks) = run_over(&fixture, &root, true);
    let refused = outcome.expect_err("the shell probe refused");
    assert_eq!(refused.reached, Prefix::P3c);
    assert!(
        matches!(*refused.disposition, Disposition::BothHalvesRemoved { .. }),
        "{:?}",
        refused.disposition
    );
    assert!(
        std::fs::symlink_metadata(root.manager.execution_root()).is_err(),
        "the claimed root is gone"
    );
    assert!(!fixture.public().exists() && !fixture.private().exists());
    let removals = [
        EffectSiteId::Worktree(crate::topology::effects::WorktreeSite::RemoveExecutionRoot),
        EffectSiteId::RunDir(RunDirSite::RemovePrivateHusk),
        EffectSiteId::RunDir(RunDirSite::RemovePublicHusk),
    ];
    assert_eq!(
        hooks.first_execution_order(&removals),
        removals.to_vec(),
        "the root is settled while the marker that locates it and the owner record that \
         authenticates the run are still there"
    );
}

/// A fixture whose repository is named with the bytes `repo` and 0xFF, so the
/// canonical path of its public directory is not Unicode text and the
/// creator's own husk cannot be proved: the owner record holds that path
/// rendered with U+FFFD, and the proof refuses every such text.
///
/// The repository is pointed at before `Fixture::manager` runs, so the
/// execution root P3c claims is this repository's.
#[cfg(target_os = "linux")]
fn unprovable_fixture(tag: &str) -> Fixture {
    use std::os::unix::ffi::OsStrExt as _;

    let mut fixture = Fixture::new(tag);
    let repo = fixture.root.join(std::ffi::OsStr::from_bytes(b"repo\xFF"));
    create_private_dir(&repo, &mut NoRunDirHooks)
        .expect("the repository whose name holds the byte 0xFF");
    fixture.repo = repo;
    let canonical = std::fs::canonicalize(&fixture.repo).expect("the repository resolves");
    assert!(
        canonical.to_str().is_none(),
        "the canonical path of the repository named with 0xFF is text, so the proof would not \
         refuse its husk for the reason this fixture is about"
    );
    fixture
}

/// A refusal after P3c settles the root this creator claimed even when the
/// husk's proof answers `Retained` (`PR787-CREATOR-ABORT-LEAVES-CLAIMED-ROOT`).
///
/// The root is this creator's by its exclusive claim, never by the husk's
/// proof, and the commit record was found absent before the proof ran. So a
/// husk the creator cannot prove its own keeps both halves, and the root goes.
///
/// **Linux only, because only there can the repository be made.** A Linux
/// name is bytes; macOS's filesystems refuse a name that is not UTF-8, and a
/// Windows name is UTF-16.
#[cfg(target_os = "linux")]
#[test]
fn a_refusal_after_p3c_settles_the_claimed_root_of_a_husk_it_cannot_prove() {
    let fixture = unprovable_fixture("p3c-unprovable-settled");
    let root = RealRoot {
        manager: fixture.manager(),
        twist: Twist::None,
    };
    let (outcome, hooks) = run_over(&fixture, &root, true);
    let refused = outcome.expect_err("the shell probe refused");
    assert_eq!(
        refused.reached,
        Prefix::P3c,
        "the refusal came at another prefix, so the root this test is about was never claimed or \
         the run went past P4"
    );
    let Disposition::Retained {
        ref reason,
        ref locator,
    } = *refused.disposition
    else {
        panic!(
            "the husk whose canonical public path is not text was not retained, so either the \
             proof proved it on a lossy record or the root kept it: {:?}",
            refused.disposition
        );
    };
    assert_eq!(
        reason.owner_field(),
        Some(crate::rundir::OwnerField::PublicDir),
        "the husk was retained for a reason other than its public path, so this fixture is not \
         the shape the finding is about: {reason}"
    );
    assert_eq!(
        locator,
        &fixture.private(),
        "the retention names another private half than the one this run made"
    );
    assert!(
        matches!(
            std::fs::symlink_metadata(root.manager.execution_root()),
            Err(ref gone) if gone.kind() == std::io::ErrorKind::NotFound
        ),
        "the execution root this creator claimed is still on disk, and nothing names it: a \
         retained husk's proof says nothing about who made the root, so only this creator could \
         have removed it"
    );
    assert!(
        fixture.public().join(MARKER).is_file(),
        "the marker is gone, so the private half of a husk nobody could prove has no locator left"
    );
    assert!(
        fixture.private().join(OWNER_RECORD).is_file(),
        "the owner record is gone, so the private half of a husk nobody could prove was touched"
    );
    for site in [RunDirSite::RemovePrivateHusk, RunDirSite::RemovePublicHusk] {
        assert!(
            !hooks.observed(EffectSiteId::RunDir(site), HookPhase::Before),
            "`RunDir.{}` ran for a husk the creator could not prove its own",
            site.name()
        );
    }
    let sentence = refused.disposition.describe();
    assert!(
        sentence.contains("neither half was deleted"),
        "the report does not say what it kept, so it may read as if the claimed root were kept \
         too: {sentence}"
    );
}

/// The root of a husk the creator cannot prove, when it cannot be settled
/// either, is named rather than silently left
/// (`PR787-CREATOR-ABORT-LEAVES-CLAIMED-ROOT`).
#[cfg(target_os = "linux")]
#[test]
fn a_claimed_root_that_cannot_be_settled_is_named_when_the_husk_cannot_be_proved() {
    let fixture = unprovable_fixture("p3c-unprovable-kept");
    let root = RealRoot {
        manager: fixture.manager(),
        twist: Twist::ContentAfterClaim,
    };
    let (outcome, hooks) = run_over(&fixture, &root, true);
    let refused = outcome.expect_err("the shell probe refused");
    assert_eq!(
        refused.reached,
        Prefix::P3c,
        "the refusal came at another prefix, so the root this test is about was never claimed or \
         the run went past P4"
    );
    let Disposition::ExecutionRootRetained {
        root: ref kept,
        ref public,
        ref locator,
        ref detail,
    } = *refused.disposition
    else {
        panic!(
            "a claimed root holding content this run did not make was not named, so the operator \
             is not told it is still on disk: {:?}",
            refused.disposition
        );
    };
    assert_eq!(
        kept,
        root.manager.execution_root(),
        "the report names another root than the one this creator claimed"
    );
    assert_eq!(
        public,
        &fixture.public(),
        "the report names another public directory than this run's"
    );
    assert_eq!(
        locator.as_ref(),
        Some(&fixture.private()),
        "the report does not name the private half kept with the root, so the operator cannot \
         find it"
    );
    assert!(
        detail.contains("theirs"),
        "the report does not say why the root could not be settled: {detail}"
    );
    assert_eq!(
        names_of(root.manager.execution_root())
            .iter()
            .filter(|name| *name == "theirs")
            .count(),
        1,
        "content this run did not make was touched"
    );
    assert!(
        names_of(&root.manager.execution_root().join("theirs")).is_empty(),
        "the foreign directory's state changed, so cleanup reached into content it did not make"
    );
    assert!(
        fixture.public().join(MARKER).is_file() && fixture.private().join(OWNER_RECORD).is_file(),
        "a half of the husk that locates the kept root was deleted"
    );
    for site in [
        EffectSiteId::Worktree(crate::topology::effects::WorktreeSite::RemoveExecutionRoot),
        EffectSiteId::RunDir(RunDirSite::RemovePrivateHusk),
        EffectSiteId::RunDir(RunDirSite::RemovePublicHusk),
    ] {
        assert!(
            !hooks.observed(site, HookPhase::Before),
            "{site:?} ran although the root holds content this run did not make"
        );
    }
}

#[test]
fn a_failure_after_the_claim_leaves_a_root_that_is_this_creators_to_settle() {
    let fixture = Fixture::new("p3c-claimed-then-failed");
    let root = RealRoot {
        manager: fixture.manager(),
        twist: Twist::FailAfterClaim,
    };
    let (outcome, _) = run_over(&fixture, &root, false);
    let refused = outcome.expect_err("the create site failed after its claim");
    assert_eq!(refused.reached, Prefix::P3b);
    assert!(
        matches!(*refused.disposition, Disposition::BothHalvesRemoved { .. }),
        "{:?}",
        refused.disposition
    );
    assert!(
        std::fs::symlink_metadata(root.manager.execution_root()).is_err(),
        "the root the claim made, whole, was settled"
    );
}

#[test]
fn a_root_another_actor_puts_at_the_claim_boundary_is_refused_and_untouched() {
    let fixture = Fixture::new("p3c-another-actor");
    let root = RealRoot {
        manager: fixture.manager(),
        twist: Twist::AnotherActorFirst,
    };
    let (outcome, hooks) = run_over(&fixture, &root, false);
    let refused = outcome.expect_err("the claim found a root already there");
    assert_eq!(refused.reached, Prefix::P3b);
    assert!(
        refused
            .error
            .to_string()
            .contains(&root.manager.execution_root().display().to_string()),
        "{}",
        refused.error
    );
    assert!(
        matches!(*refused.disposition, Disposition::BothHalvesRemoved { .. }),
        "the halves this run made are reclaimed: {:?}",
        refused.disposition
    );
    assert!(
        scaffolding_only(root.manager.execution_root()),
        "the other actor's root is exactly as it made it"
    );
    assert!(
        !hooks.observed(
            EffectSiteId::Worktree(crate::topology::effects::WorktreeSite::RemoveExecutionRoot),
            HookPhase::Before
        ),
        "the creator never reached for a root it did not claim"
    );
}

#[test]
fn a_claimed_root_the_creator_cannot_settle_keeps_the_husk_that_locates_it() {
    for (tag, twist, says) in [
        ("p3c-content", Twist::ContentAfterClaim, "theirs"),
        (
            "p3c-removal-fails",
            Twist::RemovalFails,
            "RemoveExecutionRoot",
        ),
    ] {
        let fixture = Fixture::new(tag);
        let root = RealRoot {
            manager: fixture.manager(),
            twist,
        };
        let (outcome, _) = run_over(&fixture, &root, true);
        let refused = outcome.expect_err("the shell probe refused");
        let Disposition::ExecutionRootRetained {
            root: kept,
            public,
            locator,
            detail,
        } = &*refused.disposition
        else {
            panic!("{tag}: {:?}", refused.disposition);
        };
        assert_eq!(kept, root.manager.execution_root(), "{tag}");
        assert!(detail.contains(says), "{tag}: {detail}");
        assert_eq!(public, &fixture.public(), "{tag}");
        assert_eq!(locator.as_ref(), Some(&fixture.private()), "{tag}");
        assert!(
            std::fs::symlink_metadata(root.manager.execution_root()).is_ok(),
            "{tag}: the root is kept"
        );
        assert!(
            fixture.public().join(crate::rundir::MARKER).is_file(),
            "{tag}: the marker that locates it is kept"
        );
        assert!(
            matches!(
                prove_private_half_ownership(
                    &fixture.public(),
                    &fixture.repo_key,
                    &fixture.private_root
                ),
                PrivateHalfOwnership::Proven(_)
            ),
            "{tag}: and the proof still authenticates the husk"
        );
    }
}

#[test]
fn a_claimed_root_whose_private_half_is_gone_is_settled_before_the_public_husk_goes() {
    for (tag, twist) in [
        ("p3c-unbound-pruned", Twist::None),
        ("p3c-unbound-kept", Twist::ContentAfterClaim),
    ] {
        let fixture = Fixture::new(tag);
        let mut hooks = TestHooks::new();
        let public = fixture.public();
        let marker = CreatingMarker {
            run_id: RUN_ID.to_owned(),
            repo_key: fixture.repo_key.as_str().to_owned(),
            private_dir: fixture
                .checked()
                .private_dir()
                .to_string_lossy()
                .into_owned(),
            incarnation: INCARNATION.to_owned(),
            pid: 4242,
            runner_policy_sha256: host_digest(),
        };
        create_public_dir(&public, &mut NoRunDirHooks).expect("P0");
        stage_marker(&public, &marker, &mut NoRunDirHooks).expect("P1a");
        publish_marker(&public, &mut NoRunDirHooks).expect("P1b");
        let root = RealRoot {
            manager: fixture.manager(),
            twist,
        };
        root.create(&mut crate::workspace_manager::NoHooks)
            .expect("this creator's claim");
        let lock = RunLock::acquire_hooked(&public, hooks.rundir()).expect("the run lock is free");

        let mut aborted = Aborted {
            reached: Prefix::P3c,
            paths: RunPaths::from_parts(public.clone(), fixture.private()),
            lock: Some(lock),
            repo_key: fixture.repo_key.clone(),
            private_root: fixture.private_root_canonical(),
            run_id: RUN_ID.to_owned(),
            root: RootClaim::Owned,
            error: UpstrokeError::Refused {
                message: "the step that stopped the run".to_owned(),
            },
        };
        let disposition = stat_after_error(&mut aborted, &root, &mut hooks);

        assert!(
            hooks.observed(EffectSiteId::Lock(LockSite::Release), HookPhase::Before),
            "{tag}: the run lock goes back through `Lock.Release`"
        );
        let remove_root =
            EffectSiteId::Worktree(crate::topology::effects::WorktreeSite::RemoveExecutionRoot);
        let remove_public = EffectSiteId::RunDir(RunDirSite::RemovePublicHusk);
        if twist == Twist::None {
            assert!(
                matches!(
                    disposition,
                    Disposition::PublicHalfRemoved(UnboundShape::TargetAbsent)
                ),
                "{tag}: {disposition:?}"
            );
            assert!(
                matches!(
                    std::fs::symlink_metadata(root.manager.execution_root()),
                    Err(ref gone) if gone.kind() == std::io::ErrorKind::NotFound
                ),
                "{tag}: the root this creator claimed is settled"
            );
            assert!(!public.exists(), "{tag}: then the public husk goes");
            assert_eq!(
                hooks.first_execution_order(&[remove_root, remove_public]),
                vec![remove_root, remove_public],
                "{tag}: the root is settled before the public husk, whose marker locates it"
            );
        } else {
            let Disposition::ExecutionRootRetained {
                root: ref kept,
                public: ref kept_public,
                ref locator,
                ref detail,
            } = disposition
            else {
                panic!("{tag}: {disposition:?}");
            };
            assert_eq!(kept, root.manager.execution_root(), "{tag}");
            assert_eq!(kept_public, &public, "{tag}");
            assert_eq!(locator, &None, "{tag}: no private half was bound");
            assert!(detail.contains("theirs"), "{tag}: {detail}");
            assert_eq!(
                names_of(root.manager.execution_root())
                    .iter()
                    .filter(|name| *name == "theirs")
                    .count(),
                1,
                "{tag}: content this run did not make is untouched"
            );
            assert!(
                public.join(crate::rundir::MARKER).is_file(),
                "{tag}: the public directory keeps the marker that names the run"
            );
            for site in [remove_root, remove_public] {
                assert!(
                    !hooks.observed(site, HookPhase::Before),
                    "{tag}: {site:?} ran for a root that holds content this run did not make"
                );
            }
            let sentence = disposition.describe();
            assert!(
                sentence.contains("No private half was bound to it any more"),
                "{tag}: {sentence}"
            );
            assert!(
                !sentence.contains("owner record are kept"),
                "{tag}: {sentence}"
            );
        }
        assert!(!disposition.removed_the_private_half(), "{tag}");
    }
}

#[test]
fn a_root_already_there_before_the_run_is_refused_before_anything_is_published() {
    let fixture = Fixture::new("p3c-preexisting");
    let root = RealRoot {
        manager: fixture.manager(),
        twist: Twist::None,
    };
    root.manager
        .create_execution_root(&mut crate::workspace_manager::NoHooks)
        .expect("a root already there");
    let (outcome, hooks) = run_over(&fixture, &root, false);
    let refused = outcome.expect_err("the admission refuses");
    assert_eq!(refused.reached, Prefix::Nothing);
    assert!(
        matches!(*refused.disposition, Disposition::NothingCreated),
        "{:?}",
        refused.disposition
    );
    assert!(
        !fixture.public().exists(),
        "no husk could lead a census to it"
    );
    assert!(
        scaffolding_only(root.manager.execution_root()),
        "the root is exactly as it was"
    );
    assert!(
        !hooks.observed(
            EffectSiteId::RunDir(RunDirSite::CreatePublicDir),
            HookPhase::Before
        ),
        "nothing was published"
    );
}

#[test]
fn a_kill_after_p3c_leaves_a_husk_the_census_keeps_with_its_root() {
    use crate::engine::topology::startup::RunDirOutcome;

    let fixture = Fixture::new("kill-p3c-root");
    let code = spawn_and_wait(
        "engine::topology::create::tests::create_root_kill_child",
        &fixture.root,
        "p3c",
        0,
    );
    assert_ne!(code, Some(0), "the child must have died");
    let manager =
        WorkspaceManager::derive(&fixture.repo, &fixture.private_root, RUN_ID, INCARNATION)
            .expect("the run's manager");
    assert!(
        scaffolding_only(manager.execution_root()),
        "the killed creator left the root it claimed"
    );

    let mut hooks = TestHooks::new();
    let report = census_of(&fixture, &mut hooks);
    let [entry] = report.entries() else {
        panic!("one husk: {report:?}");
    };
    assert!(
        matches!(
            &entry.outcome,
            RunDirOutcome::RootRetained { root: Some(kept), .. } if kept == manager.execution_root()
        ),
        "{report:?}"
    );
    assert!(
        fixture.public().join(MARKER).is_file() && fixture.private().join(OWNER_RECORD).is_file(),
        "the marker that locates the root and the owner record that authenticates the run stay"
    );
    assert!(
        scaffolding_only(manager.execution_root()),
        "and the census left the root as it was"
    );
}
