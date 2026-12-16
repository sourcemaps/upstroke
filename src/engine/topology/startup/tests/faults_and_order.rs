#[cfg(test)]
mod this_file_is_test_only {}

use super::*;

// ===========================================================================
// The census as a whole
// ===========================================================================

/// The report is **total**: one entry per directory, in run-id order, and every
/// outcome kind of the closed set is reachable.
///
/// A single census over one directory of every shape. Two claims a per-shape
/// suite cannot make: that a census of many directories does not stop at the
/// first reclaim, and that [`RunDirOutcome::KINDS`] is covered rather than
/// merely declared.
#[test]
fn the_census_answer_is_total_and_covers_every_outcome_kind() {
    let fixture = Fixture::new("total");

    // reclaimed-public-only
    let bare = "01AAAA00000000000000000000";
    Husk::at_p0(&fixture, bare);
    // reclaimed-both-halves
    let bound = "01BBBB00000000000000000000";
    Husk::at_p0(&fixture, bound)
        .stage_marker()
        .publish_marker()
        .create_private()
        .publish_owner();
    // retained
    let retained = "01CCCC00000000000000000000";
    Husk::at_p0(&fixture, retained)
        .stage_marker()
        .publish_marker()
        .create_private();
    // repaired-stale-marker
    let repaired = "01DDDD00000000000000000000";
    Husk::at_p0(&fixture, repaired)
        .stage_marker()
        .publish_marker()
        .commit_log();
    // committed
    let committed = "01EEEE00000000000000000000";
    Husk::at_p0(&fixture, committed).commit_log();
    // skipped
    let skipped = "01FFFF00000000000000000000";
    let locked = Husk::at_p0(&fixture, skipped)
        .stage_marker()
        .publish_marker()
        .create_private()
        .publish_owner();
    let lock = RunLock::acquire(&locked.public()).expect("the run lock");
    // unreclaimable. Sorted **first**, so arming the first
    // `RunDir.RemovePublicHusk` call reaches this directory and not `bare`'s —
    // and so the census's "it did not stop at the first failure" is exercised by
    // every other row of this test.
    let stuck = "010000STUCK000000000000000";
    let stuck_husk = Husk::at_p0(&fixture, stuck);
    // root-retained: a proven husk whose run's execution-root path is occupied.
    let rooted = "01GGGG00000000000000000000";
    Husk::at_p0(&fixture, rooted)
        .stage_marker()
        .publish_marker()
        .create_private()
        .publish_owner();
    root_at_the_husks_path(&fixture, rooted);

    let (report, _) =
        fixture.run_census_armed(None, (RunDirSite::RemovePublicHusk, HookPhase::Before, 1));

    let ids: Vec<&str> = report
        .entries()
        .iter()
        .map(|entry| entry.run_id.as_str())
        .collect();
    assert_eq!(
        ids,
        vec![
            stuck, bare, bound, retained, repaired, committed, skipped, rooted
        ],
        "one entry per directory, in run-id order"
    );
    assert_eq!(
        report
            .of(stuck)
            .expect("the refusing directory is an entry")
            .outcome
            .kind(),
        "unreclaimable"
    );
    assert!(
        exists(&stuck_husk.public()),
        "the arming is `Before`, so the directory is still there"
    );

    let mut kinds: Vec<&str> = report
        .entries()
        .iter()
        .map(|entry| entry.outcome.kind())
        .collect();
    kinds.sort_unstable();
    let mut expected: Vec<&str> = RunDirOutcome::KINDS.to_vec();
    expected.sort_unstable();
    assert_eq!(
        kinds, expected,
        "every outcome of the closed set is exercised exactly once"
    );

    assert_eq!(report.reclaimed().len(), 2);
    assert_eq!(report.retained().len(), 1);
    assert_eq!(report.repaired().len(), 1);
    assert_eq!(report.skipped().len(), 1);
    assert_eq!(report.unreclaimable().len(), 1);
    assert!(report.possibly_committed().is_empty());
    assert!(
        report.retained().iter().all(|entry| entry.run_id != stuck),
        "an unreclaimable directory is a sibling of the retentions, not one of \
         them: it carries no `RetainReason`"
    );
    for entry in report.entries() {
        assert!(
            !entry.describe().is_empty(),
            "every entry names what was done and why"
        );
    }
    drop(lock);
}

/// **One directory the filesystem will not let go of does not end the census.**
///
/// The census's answer to "cannot be reclaimed" is INV-15's everywhere else:
/// retained and reported. It has to be here too, because this is the same
/// function `upstroke resume` calls: a dead run that left a provable husk whose
/// private half cannot be removed — `EACCES`, `EPERM`, `EBUSY`, or on Windows
/// any still-open handle — used to make `upstroke resume <id>` fail for every
/// run in the repository, on every attempt, for a different run's residue.
///
/// Three claims, and the third is what makes the first two mean anything:
///
/// * the census returns `Ok` and the failing directory is an entry naming the
///   step that refused and carrying the error;
/// * **the public half is still there, marker and all** — `.creating` is the
///   private half's only locator, so a private removal that refused must not be
///   followed by the public one;
/// * the directory sorting **after** it was still censused and still reclaimed.
///   A census that returned early would leave that one on disk and every
///   assertion about the first one green.
#[test]
fn a_husk_whose_private_half_cannot_be_removed_is_reported_and_the_census_continues() {
    let fixture = Fixture::new("unreclaimable");
    // Sorted: the refusing husk first, so "the census continued" is a claim
    // about the one after it.
    let stuck = "01AAAASTUCK000000000000000";
    let after = "01ZZZZAFTER000000000000000";
    let stuck_husk = Husk::at_p0(&fixture, stuck)
        .stage_marker()
        .publish_marker()
        .create_private()
        .publish_owner();
    let after_husk = Husk::at_p0(&fixture, after)
        .stage_marker()
        .publish_marker()
        .create_private()
        .publish_owner();
    let stuck_private = tree_bytes(&stuck_husk.private());
    assert!(!stuck_private.is_empty());

    let (report, seen) =
        fixture.run_census_armed(None, (RunDirSite::RemovePrivateHusk, HookPhase::Before, 1));

    let entry = report
        .of(stuck)
        .expect("the refusing directory is an entry");
    let RunDirOutcome::Unreclaimable { step, detail } = &entry.outcome else {
        panic!("the failure is not an outcome: {:?}", entry.outcome);
    };
    assert_eq!(*step, FailedStep::PrivateHalf);
    assert!(!detail.is_empty(), "the error was dropped");
    assert_eq!(report.unreclaimable().len(), 1);
    assert!(
        entry.describe().contains("only locator"),
        "the operator is not told why the public half was kept: {}",
        entry.describe()
    );

    // The public half, marker and all.
    assert!(exists(&stuck_husk.public()), "the public half is gone");
    assert!(
        exists(&stuck_husk.public().join(MARKER)),
        "the private half's only locator is gone"
    );
    assert_eq!(
        tree_bytes(&stuck_husk.private()),
        stuck_private,
        "the arming is `Before`, so the removal never ran"
    );

    // And the census did not stop.
    assert_eq!(
        report
            .of(after)
            .expect("the next directory is censused")
            .outcome,
        RunDirOutcome::ReclaimedBothHalves,
        "the census returned early and left the directory after the failure"
    );
    assert!(!exists(&after_husk.public()));
    assert!(!exists(&after_husk.private()));
    assert_eq!(
        seen.count(
            EffectSiteId::RunDir(RunDirSite::RemovePrivateHusk),
            HookPhase::Before
        ),
        2,
        "the proof-token funnel was entered once per provable husk"
    );
}

/// The three predicates, over the three failing steps that can leave a private
/// half in three different states.
///
/// `deleted_a_private_half` stays **alethic** — a test that states "nothing
/// private was deleted" reads it, so it may not answer `true` on a removal that
/// returned an error. `may_have_deleted_a_private_half` is the epistemic
/// sibling, and the pair is what tells the two opposite failures apart: the
/// private removal that refused (nothing known) from the public removal that
/// refused after the private half went (the private half really is gone).
#[test]
fn a_failed_step_answers_the_alethic_and_epistemic_predicates_apart() {
    let table = [
        (FailedStep::PublicHalf, false, false, false),
        (FailedStep::PrivateHalf, false, false, true),
        (FailedStep::PublicHalfAfterPrivate, true, true, true),
        (FailedStep::StaleMarker, false, false, false),
    ];
    assert_eq!(
        table.len(),
        FailedStep::ALL.len(),
        "a step was added to the closed set and not to this table"
    );
    let mut names = Vec::new();
    for (step, reclaimed, deleted, may_have) in table {
        let outcome = RunDirOutcome::Unreclaimable {
            step,
            detail: "permission denied".to_owned(),
        };
        assert_eq!(outcome.reclaimed_anything(), reclaimed, "{}", step.name());
        assert_eq!(outcome.deleted_a_private_half(), deleted, "{}", step.name());
        assert_eq!(
            outcome.may_have_deleted_a_private_half(),
            may_have,
            "{}",
            step.name()
        );
        assert_eq!(outcome.kind(), "unreclaimable");
        assert!(!step.what_failed().is_empty());
        names.push(step.name());
    }
    assert_eq!(
        names,
        FailedStep::ALL
            .iter()
            .map(|step| step.name())
            .collect::<Vec<_>>(),
        "the table must cover the closed set, in its order"
    );

    // The pair the epistemic predicate exists for: two failures whose private
    // halves are in opposite states must not answer the two questions alike.
    let refused = RunDirOutcome::Unreclaimable {
        step: FailedStep::PrivateHalf,
        detail: "e".to_owned(),
    };
    let after = RunDirOutcome::Unreclaimable {
        step: FailedStep::PublicHalfAfterPrivate,
        detail: "e".to_owned(),
    };
    assert_ne!(
        (
            refused.deleted_a_private_half(),
            refused.may_have_deleted_a_private_half()
        ),
        (
            after.deleted_a_private_half(),
            after.may_have_deleted_a_private_half()
        ),
    );
}

/// A public removal that refuses **after** the private half went is the one
/// failure on which a private half really is gone — and the husk it leaves is
/// one the next census finishes.
#[test]
fn a_public_removal_that_refuses_after_the_private_half_went_says_so() {
    let fixture = Fixture::new("public-after-private");
    let run_id = "01AFTERPRIV0000000000000000";
    let husk = Husk::at_p0(&fixture, run_id)
        .stage_marker()
        .publish_marker()
        .create_private()
        .publish_owner();

    let (report, _) =
        fixture.run_census_armed(None, (RunDirSite::RemovePublicHusk, HookPhase::Before, 1));

    let entry = only(&report);
    assert_eq!(
        entry.outcome,
        RunDirOutcome::Unreclaimable {
            step: FailedStep::PublicHalfAfterPrivate,
            detail: match &entry.outcome {
                RunDirOutcome::Unreclaimable { detail, .. } => detail.clone(),
                other => panic!("{other:?}"),
            },
        }
    );
    assert!(
        entry.outcome.deleted_a_private_half(),
        "the private half went through the proof-token funnel and the report \
         will not say so"
    );
    assert!(!exists(&husk.private()), "the private half is still there");
    assert!(exists(&husk.public()), "the public husk is gone");

    // What is left is a husk whose marker names an absent target, which the
    // next census reclaims public-only.
    let second = fixture.run_census();
    assert_eq!(
        only(&second).outcome,
        RunDirOutcome::ReclaimedPublicOnly(UnboundShape::TargetAbsent)
    );
    assert!(!exists(&husk.public()));
}

/// The run-directory funnels' production adapter with an error returned at one
/// `(site, phase)`, recording into a harness whose export names this test.
///
/// [`ArmedRunDir`] records into a bare harness that no export reads; the four
/// witnesses below are cited by the sequential registry, whose merge check needs
/// their own observation records to hold the coordinate.
struct ExportedErrorAt {
    inner: rundir::HarnessHooks,
    at: (EffectSiteId, HookPhase),
}

impl ExportedErrorAt {
    fn new(at: (EffectSiteId, HookPhase)) -> Self {
        Self {
            inner: rundir::HarnessHooks::new(Arc::new(Mutex::new(HookHarness::new()))),
            at,
        }
    }

    fn observed(&self) -> HookHarness {
        self.inner
            .harness()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl rundir::RunDirHooks for ExportedErrorAt {
    fn hook(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        let answered = self.inner.hook(site, phase);
        if (site, phase) == self.at {
            Injection::Error
        } else {
            answered
        }
    }

    fn durability_ledger(&self) -> crate::util::DurabilityLedger {
        self.inner.durability_ledger()
    }
}

/// The husk a creator leaves when it dies after publishing its owner record: the
/// marker published, `run.lock` taken at P2 and released by the death, the
/// private half created and the owner record published. The lock file is part
/// of that prefix, so the census reads it through `rundir::is_running`'s
/// existing-but-unheld branch, as it would read a real husk.
fn husk_its_creator_left_after_taking_the_run_lock<'a>(
    fixture: &'a Fixture,
    run_id: &str,
) -> Husk<'a> {
    let husk = Husk::at_p0(fixture, run_id).stage_marker().publish_marker();
    let lock = RunLock::acquire(&husk.public()).expect("P2: the run lock");
    let husk = husk.create_private().publish_owner();
    drop(lock);
    assert!(
        exists(&husk.public().join("run.lock")),
        "the lock file the creation took stands, unheld"
    );
    husk
}

/// Gate 5's audit, row 87: `RunDir.RemovePrivateHusk`/before, recovered.
///
/// The census that refuses at the private removal's before phase keeps the
/// whole husk and says so (the test above); what that prefix is owed is the
/// **next** census, which the committed tests never ran. It reclaims the husk
/// through the proof-token funnel, private half first, then the public
/// directory with the marker last. No event log is involved.
#[test]
fn a_husk_whose_private_half_refused_removal_is_reclaimed_by_the_next_census_private_half_first() {
    let fixture = Fixture::new("private-refused-then-reclaimed");
    let husk =
        husk_its_creator_left_after_taking_the_run_lock(&fixture, "01PRIVREFUSED0000000000000");
    let private = tree_bytes(&husk.private());
    assert!(!private.is_empty());

    let site = EffectSiteId::RunDir(RunDirSite::RemovePrivateHusk);
    let mut refusing = ExportedErrorAt::new((site, HookPhase::Before));
    let first = census_run_dirs(&mut refusing, &fixture.inputs(), None)
        .expect("a funnel that refuses is an outcome, not the census's error");
    assert!(
        refusing.observed().observed(site, HookPhase::Before),
        "the refusal came at the private removal's before phase"
    );
    drop(refusing);
    assert!(
        matches!(
            only(&first).outcome,
            RunDirOutcome::Unreclaimable {
                step: FailedStep::PrivateHalf,
                ..
            }
        ),
        "{:?}",
        only(&first).outcome
    );
    assert!(exists(&husk.public().join(MARKER)), "the locator is kept");
    assert_eq!(
        tree_bytes(&husk.private()),
        private,
        "the refusal came before the removal"
    );

    let (second, seen) = fixture.run_census_observed();
    assert_eq!(only(&second).outcome, RunDirOutcome::ReclaimedBothHalves);
    assert!(!exists(&husk.private()), "the private half is gone");
    assert!(!exists(&husk.public()), "the public half is gone");
    let order: Vec<EffectSiteId> = seen
        .coverage()
        .iter()
        .filter(|seen| seen.phase == HookPhase::After)
        .map(|seen| seen.site)
        .collect();
    assert_eq!(
        order,
        vec![site, EffectSiteId::RunDir(RunDirSite::RemovePublicHusk)],
        "the next census removes the private half through the proof-token funnel, then the \
         public directory"
    );
}

/// Gate 5's audit, row 90: `RunDir.RemovePublicHusk`/after, recovered.
///
/// A census whose public removal completed and then returned an error leaves
/// the husk gone: its runs entry is removed with it. What that prefix is owed is
/// a later census that finds nothing to do, which no committed test ran over a
/// runs directory a removal emptied. No event log is involved.
#[test]
fn a_husk_whose_public_removal_erred_after_completing_is_gone_for_the_next_census() {
    let fixture = Fixture::new("public-removed-then-erred");
    let run_id = "01PUBREMOVED00000000000000";
    let husk = husk_its_creator_left_after_taking_the_run_lock(&fixture, run_id);

    let site = EffectSiteId::RunDir(RunDirSite::RemovePublicHusk);
    let mut erring = ExportedErrorAt::new((site, HookPhase::After));
    let first = census_run_dirs(&mut erring, &fixture.inputs(), None)
        .expect("a funnel that refuses is an outcome, not the census's error");
    assert!(
        erring.observed().observed(site, HookPhase::After),
        "the error came at the public removal's after phase"
    );
    drop(erring);
    assert!(
        matches!(
            only(&first).outcome,
            RunDirOutcome::Unreclaimable {
                step: FailedStep::PublicHalfAfterPrivate,
                ..
            }
        ),
        "{:?}",
        only(&first).outcome
    );
    assert!(
        !exists(&husk.private()) && !exists(&husk.public()),
        "both halves are gone: the public removal ran before its after phase erred"
    );

    let (second, seen) = fixture.run_census_observed();
    assert!(
        second.of(run_id).is_none() && second.entries().is_empty(),
        "the next census has no entry for the removed husk: {:?}",
        second.entries()
    );
    assert!(
        !seen
            .coverage()
            .iter()
            .any(|observation| matches!(observation.site, EffectSiteId::RunDir(_))),
        "and executes no run-directory funnel: {:?}",
        seen.coverage()
    );
}

/// A committed run whose public directory was moved aside when the census
/// planned and put back before it acted keeps its `events.jsonl`, byte for
/// byte.
///
/// `scan` and `apply` look at the directory at two different times. With
/// the directory renamed aside, its path holds nothing. An absent directory
/// lists empty, so the census plans the `Bare` husk's reclaim. With the
/// directory renamed back, the same path holds a committed run.
/// `remove_public_husk`, which this arm called before, lists the directory
/// again when it acts, empties it and deletes the log; this test fails
/// against that arm. Removed by its planned shape, `Bare` is one `remove_dir`
/// and nothing else, which a non-empty directory refuses. The arm then
/// answers `Unreclaimable` at the public half and the run is untouched.
#[test]
fn a_committed_run_put_back_after_a_bare_plan_keeps_its_event_log() {
    let fixture = Fixture::new("put-back-after-bare-plan");
    let run_id = "01PUTBACK00000000000000000";
    let husk = Husk::at_p0(&fixture, run_id)
        .create_private()
        .publish_owner()
        .publish_commit_record()
        .commit_log();
    let public = husk.public();
    let log = public.join(rundir::EVENT_LOG);
    assert_eq!(rundir::classify_run_dir(&public), RunDirClass::Committed);
    let log_before = fs::read(&log).expect("the committed log");
    let public_before = tree_bytes(&public);
    let private_before = tree_bytes(&husk.private());

    let aside = fixture.root.join("aside");
    crate::workspace_manager::fixture::rename(&public, &aside);
    let scanned = scan(run_id, &fixture.inputs(), None);
    assert!(
        matches!(scanned.plan, Planned::ReclaimPublicOnly(UnboundShape::Bare)),
        "an absent public directory is planned as the bare husk: {:?}",
        scanned.plan
    );
    crate::workspace_manager::fixture::rename(&aside, &public);

    let outcome = apply(&mut rundir::NoHooks, &scanned.public, scanned.plan);

    assert!(
        matches!(
            outcome,
            RunDirOutcome::Unreclaimable {
                step: FailedStep::PublicHalf,
                ..
            }
        ),
        "a bare plan refuses a directory that is no longer bare: {outcome:?}"
    );
    assert!(!outcome.reclaimed_anything());
    assert_eq!(
        fs::read(&log).expect("the log is still there"),
        log_before,
        "events.jsonl is byte-identical afterwards"
    );
    assert_eq!(
        tree_bytes(&public),
        public_before,
        "so is the rest of the public half"
    );
    assert_eq!(
        tree_bytes(&husk.private()),
        private_before,
        "and the private half"
    );
    assert_eq!(rundir::classify_run_dir(&public), RunDirClass::Committed);
}

/// Gate 5's audit, rows 69 and 129: the creation prefix P2, the marker
/// published and the run lock taken, with the private half not yet created.
///
/// A process that dies there leaves `run.lock` on disk, unheld, and
/// `rundir::is_running` answers an existing unheld lock file on a different
/// branch from an absent one. `marker_with_absent_private_target_reclaims_public_only`
/// plants no lock file, so it does not reach that branch (review round 4 of the
/// gate report: a mutation making the unheld-file branch answer "running" left it
/// green). Each witness takes the lock through its funnel and leaves it released
/// on disk: after an error at `Lock.AcquireRun`'s after phase (row 129), and
/// after the lock was held and an error came at `RunDir.CreatePrivateDir`'s
/// before phase (row 69). The census then reclaims the husk public-only.
fn a_creation_prefix_with_a_released_run_lock_is_reclaimed_public_only(
    run_id: &str,
    construct: impl FnOnce(&Husk<'_>) -> HookHarness,
    coordinate: (EffectSiteId, HookPhase),
) {
    let fixture = Fixture::new(run_id);
    let husk = Husk::at_p0(&fixture, run_id)
        .stage_marker()
        .publish_marker();
    let seen = construct(&husk);
    assert!(
        seen.observed(coordinate.0, coordinate.1),
        "the prefix ends at `{}` ({})",
        coordinate.0,
        coordinate.1
    );
    assert!(
        exists(&husk.public().join("run.lock")),
        "the lock file the creation took stands"
    );
    assert!(!exists(&husk.private()), "and no private half was created");

    let report = fixture.run_census();
    assert_eq!(
        only(&report).outcome,
        RunDirOutcome::ReclaimedPublicOnly(UnboundShape::TargetAbsent)
    );
    assert!(!exists(&husk.public()));
}

#[test]
fn a_run_lock_whose_acquisition_erred_after_taking_it_leaves_a_husk_the_census_reclaims_public_only()
 {
    let coordinate = (
        EffectSiteId::Lock(crate::topology::effects::LockSite::AcquireRun),
        HookPhase::After,
    );
    a_creation_prefix_with_a_released_run_lock_is_reclaimed_public_only(
        "01RUNLOCKAFTER000000000000",
        |husk| {
            let mut erring = ExportedErrorAt::new(coordinate);
            assert!(
                RunLock::acquire_hooked(&husk.public(), &mut erring).is_err(),
                "the acquisition returns the injected error"
            );
            erring.observed()
        },
        coordinate,
    );
}

#[test]
fn a_creation_stopped_before_its_private_half_leaves_a_released_run_lock_the_census_reclaims_public_only()
 {
    let coordinate = (
        EffectSiteId::RunDir(RunDirSite::CreatePrivateDir),
        HookPhase::Before,
    );
    a_creation_prefix_with_a_released_run_lock_is_reclaimed_public_only(
        "01PRIVATEBEFORE00000000000",
        |husk| {
            let lock = RunLock::acquire(&husk.public()).expect("P2: the run lock");
            let mut erring = ExportedErrorAt::new(coordinate);
            assert!(
                rundir::create_private_dir(&husk.private(), &mut erring).is_err(),
                "the private half's creation returns the injected error"
            );
            drop(lock);
            erring.observed()
        },
        coordinate,
    );
}

/// The entries of `dir`, by name, sorted.
fn names_in(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Gate 5's audit, row 80: `RunDir.WritePlan`/after, recovered.
///
/// A creator that stops once its plan is written leaves the marker published,
/// `run.lock` (and on Unix the cleanup lease file) taken at P2 and released,
/// the private half with its owner record and its skeleton, the plan, and no
/// log: P5 opens the log after the plan.
/// `bound_husk_without_commit_record_reclaimed_private_then_public` plants a plan
/// beside no lock file and no skeleton, so its census reads
/// `rundir::is_running`'s absent-file branch, which the gate's third run declined
/// for this row as review round 2 of #292 declined it for rows 87 and 90. Here
/// the lock is the real `RunLock`, taken before the private half as P2 takes it
/// and held across the plan's write; the error comes at that write's after
/// phase, with the plan's bytes on disk; and the lock is released with nothing
/// cleaned up, as a death releases it. The census reads the existing unheld lock
/// file, proves the husk its creator's and reclaims both halves, the private
/// half first. No event log is involved: the prefix holds none and the census
/// appends nothing.
#[test]
fn a_creation_stopped_after_writing_its_plan_leaves_a_husk_the_census_reclaims_private_half_first()
{
    let run_id = "01PLANWRITTEN0000000000000";
    let plan: &[u8] = b"{\"tasks\":[]}\n";
    let fixture = Fixture::new(run_id);
    let coordinate = (
        EffectSiteId::RunDir(RunDirSite::WritePlan),
        HookPhase::After,
    );

    let husk = Husk::at_p0(&fixture, run_id)
        .stage_marker()
        .publish_marker();
    let lock = RunLock::acquire(&husk.public()).expect("P2: the run lock");
    let husk = husk.create_private().publish_owner().create_skeleton();
    let mut erring = ExportedErrorAt::new(coordinate);
    assert!(
        rundir::write_plan(&husk.public(), plan, &mut erring).is_err(),
        "the plan's write returns the injected error"
    );
    assert!(
        erring.observed().observed(coordinate.0, coordinate.1),
        "the prefix ends at `{}` ({})",
        coordinate.0,
        coordinate.1
    );
    drop(erring);
    drop(lock);

    let mut left_in_public = vec![
        MARKER.to_owned(),
        rundir::PLAN.to_owned(),
        "run.lock".to_owned(),
    ];
    if cfg!(unix) {
        left_in_public.push("cleanup.lock".to_owned());
    }
    left_in_public.sort();
    assert_eq!(
        names_in(&husk.public()),
        left_in_public,
        "the marker, the lock files P2 took and the plan, and no log"
    );
    assert_eq!(
        fs::read(husk.public().join(rundir::PLAN)).expect("the plan was written"),
        plan,
        "the error came after the plan's bytes were written"
    );
    assert_eq!(
        names_in(&husk.private()),
        vec![
            "gate-worktrees".to_owned(),
            "gates".to_owned(),
            OWNER_RECORD.to_owned(),
            "reviews".to_owned(),
            "settings".to_owned(),
            "transcripts".to_owned(),
        ],
        "the owner record and the private skeleton, and no commit record"
    );
    assert!(
        !rundir::is_running(&husk.public()),
        "the lock file the creation took stands, unheld"
    );
    assert_eq!(
        rundir::classify_run_dir(&husk.public()),
        RunDirClass::Husk,
        "a directory with a plan and no log is a husk"
    );

    let (report, seen) = fixture.run_census_observed();
    assert_eq!(only(&report).outcome, RunDirOutcome::ReclaimedBothHalves);
    assert!(!exists(&husk.private()), "the private half is gone");
    assert!(
        !exists(&husk.public()),
        "the public half is gone, the plan and the released lock with it"
    );
    let order: Vec<EffectSiteId> = seen
        .coverage()
        .iter()
        .filter(|seen| seen.phase == HookPhase::After)
        .map(|seen| seen.site)
        .collect();
    assert_eq!(
        order,
        vec![
            EffectSiteId::RunDir(RunDirSite::RemovePrivateHusk),
            EffectSiteId::RunDir(RunDirSite::RemovePublicHusk),
        ],
        "the census removes the private half through the proof-token funnel, then the public \
         directory"
    );
    assert!(
        fixture.run_census().entries().is_empty(),
        "and the next census finds no run directory"
    );
}

/// A runs directory that exists and cannot be enumerated **refuses**.
///
/// `rundir::run_dir_names` answers an unreadable runs root and an empty one with
/// the same empty vector, so a census that believed it would report success
/// having scanned nothing — and, since the walk is the only way this census
/// reaches a directory, would silently skip the resuming run's own stale-marker
/// repair too. That is not a retention: no census happened, and no report can
/// say so.
///
/// The runs root is planted as a **file**, through the `Event` funnel, which is
/// the one writer of an arbitrary path this module can reach; a permission bit
/// is not, because `std::fs::set_permissions` is on the effect denylist. A file
/// gives `ENOTDIR` on Unix and `ERROR_DIRECTORY` on Windows, and neither is
/// `NotFound` — which is the one error this function is allowed to read as an
/// emptiness.
#[test]
fn an_unreadable_runs_directory_refuses_rather_than_censusing_nothing() {
    let fixture = Fixture::new("unreadable-runs");
    let runs = rundir::runs_root(&fixture.repo);
    rundir::create_private_dir(runs.parent().expect("`.upstroke`"), &mut rundir::NoHooks)
        .expect("the `.upstroke` directory");
    append_line(&runs, run_started("01FILEATRUNSROOT0000000000"));
    assert!(runs.is_file(), "the runs root must be a file for this test");

    assert!(
        rundir::run_dir_names(&fixture.repo).is_empty(),
        "the swallow this test is about did not happen"
    );
    let error = census_run_dirs(&mut rundir::NoHooks, &fixture.inputs(), None)
        .expect_err("an unreadable runs directory is not an empty one");
    let text = error.to_string();
    assert!(
        text.contains(&runs.display().to_string()),
        "the refusal does not name what could not be enumerated: {text}"
    );
}

/// `startup_census` consumes the worktree-lock witness and **returns**
/// `FreshCensused`, having run both halves.
///
/// The ordering is the call: there is no `FreshCensused` without a
/// `WorktreeLocked` having been given up, and the lock comes back inside the
/// witness because `run_creation` holds it "across the startup census and the
/// whole run". Both halves censused the **same** `R` — one field, not two
/// parameters a caller can disagree with itself about.
#[test]
fn startup_census_returns_the_witness_and_runs_both_halves() {
    let fixture = Fixture::new("fresh-witness");
    let run_id = "01FRESH0000000000000000000";
    let husk = Husk::at_p0(&fixture, run_id)
        .stage_marker()
        .publish_marker()
        .create_private()
        .publish_owner();

    let locked = WorktreeLocked::from(fixture.worktree_lock());
    let mut hooks = crate::engine::topology::seams::NoTopologyHooks::new();
    let censused = startup_census(locked, &mut hooks, &fixture.inputs()).expect("the census");

    assert_eq!(
        censused.census().containers().private_root(),
        fixture.private_root.as_path(),
        "half (a) censused the one authorized root, which is half (b)'s root too"
    );
    assert!(
        censused.census().containers().report().reclaimed.is_empty(),
        "no containers to reclaim in this fixture"
    );
    assert_eq!(
        censused
            .census()
            .run_dirs()
            .of(run_id)
            .expect("half (b) ran")
            .outcome,
        RunDirOutcome::ReclaimedBothHalves,
        "half (b) ran, and the witness carries its report"
    );
    assert!(!exists(&husk.private()));

    // The lock is still held: the witness carries it, so a caller that takes
    // the witness apart is the one that decides when the exclusion ends.
    let (locked, census) = censused.into_parts();
    assert_eq!(census.run_dirs().entries().len(), 1);
    drop(locked);
}

/// A census of an empty repository is an empty report, not a failure.
///
/// Also the control for
/// [`an_unreadable_runs_directory_refuses_rather_than_censusing_nothing`]:
/// without it, "refuses when it cannot enumerate" would be satisfied by
/// refusing always, and the first write command in a repository would never
/// run. The absent runs root is asserted rather than assumed, because that is
/// the shape being distinguished from the unreadable one.
#[test]
fn an_empty_runs_directory_censuses_to_an_empty_report() {
    let fixture = Fixture::new("empty");
    assert!(
        !rundir::runs_root(&fixture.repo).exists(),
        "the control must be the absent runs root, not an empty one"
    );
    let report = fixture.run_census();
    assert!(report.entries().is_empty());
    assert!(report.reclaimed().is_empty());
    assert!(report.retained().is_empty());
    assert!(report.unreclaimable().is_empty());
}

/// Half (a) refusing means half (b) never touches the disk.
///
/// The runtime is **reached** and refuses to list: `discover_by_label` will not
/// proceed without an answer, because "a runtime that answers and will not list
/// cannot prove that no labeled container of a dead owner is still running".
/// The husk beside it is fully provable, so a census that had proceeded to half
/// (b) would have deleted it — which is what makes "(a) then (b)" measurable
/// rather than asserted.
#[test]
fn a_refusal_in_half_a_leaves_half_b_untouched() {
    let fixture = Fixture::new("half-a-refuses");
    let run_id = "01HALFA0000000000000000000";
    let husk = Husk::at_p0(&fixture, run_id)
        .stage_marker()
        .publish_marker()
        .create_private()
        .publish_owner();
    let before = tree_bytes(&husk.private());
    assert!(!before.is_empty());

    let inputs = CensusInputs {
        runtime: &RefusingRuntime,
        ..fixture.inputs()
    };
    let locked = WorktreeLocked::from(fixture.worktree_lock());
    let mut hooks = crate::engine::topology::seams::NoTopologyHooks::new();

    let error = startup_census(locked, &mut hooks, &inputs)
        .expect_err("half (a) refuses when the runtime answers and will not list");

    assert!(
        matches!(error, UpstrokeError::Refused { .. }),
        "expected a refusal, got {error:?}"
    );
    assert_eq!(
        tree_bytes(&husk.private()),
        before,
        "half (a) refused, so half (b) performed no effect"
    );
    assert!(exists(&husk.public()));

    // The control: the same fixture, a runtime that is merely unreachable, so
    // half (a) proceeds and half (b) runs. Without it the assertions above
    // would pass against a census that never ran either half.
    let locked = WorktreeLocked::from(fixture.worktree_lock());
    let mut hooks = crate::engine::topology::seams::NoTopologyHooks::new();
    let censused = startup_census(locked, &mut hooks, &fixture.inputs()).expect("the census");
    assert_eq!(
        censused
            .census()
            .run_dirs()
            .of(run_id)
            .expect("half (b) ran")
            .outcome,
        RunDirOutcome::ReclaimedBothHalves,
    );
    assert!(!exists(&husk.private()));
}
