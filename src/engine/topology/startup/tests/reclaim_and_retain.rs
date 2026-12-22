#[cfg(test)]
mod this_file_is_test_only {}

use super::*;

// ===========================================================================
// (i) Nothing private is bound
// ===========================================================================

/// `bare_directory_reclaimed` — P0.
///
/// "A bare directory … is reclaimed (no private half exists by ordering)."
#[test]
fn bare_directory_reclaimed() {
    let fixture = Fixture::new("bare");
    let husk = Husk::at_p0(&fixture, "01BARE00000000000000000000");

    let report = fixture.run_census();

    assert_eq!(
        only(&report).outcome,
        RunDirOutcome::ReclaimedPublicOnly(UnboundShape::Bare)
    );
    assert!(!exists(&husk.public()), "the public directory is gone");
    assert!(
        !exists(&fixture.private("01BARE00000000000000000000")),
        "no private half ever existed"
    );
}

/// `staged_marker_only_reclaimed` — P1a.
///
/// "…or one holding only a staged `.creating.tmp` (no marker, no other
/// content)". The marker was never published, so by the publication order no
/// private half can exist.
#[test]
fn staged_marker_only_reclaimed() {
    let fixture = Fixture::new("staged");
    let husk = Husk::at_p0(&fixture, "01STAGED000000000000000000").stage_marker();
    assert!(exists(&husk.public().join(MARKER_STAGED)));
    assert!(!exists(&husk.public().join(MARKER)));

    let report = fixture.run_census();

    assert_eq!(
        only(&report).outcome,
        RunDirOutcome::ReclaimedPublicOnly(UnboundShape::StagedMarkerOnly)
    );
    assert!(!exists(&husk.public()));
}

/// `marker_with_absent_private_target_reclaims_public_only` — P1b/P2, **and the
/// convergence claim**.
///
/// "If the marker's private target does not exist the public husk alone is
/// reclaimed." This is also exactly the residue a kill *mid-census* leaves:
/// `apply` removes the private half first and the public directory with the
/// marker last, so a process that dies between the two leaves a published marker
/// whose target is gone — and the next census finishes the job. "A kill
/// mid-census leaves a husk the next census completes" is this row.
#[test]
fn marker_with_absent_private_target_reclaims_public_only() {
    let fixture = Fixture::new("target-absent");
    let husk = Husk::at_p0(&fixture, "01ABSENT000000000000000000")
        .stage_marker()
        .publish_marker();
    assert!(exists(&husk.public().join(MARKER)));
    assert!(!exists(&husk.private()), "the target was never created");

    let report = fixture.run_census();
    let entry = only(&report);

    assert_eq!(
        entry.outcome,
        RunDirOutcome::ReclaimedPublicOnly(UnboundShape::TargetAbsent)
    );
    assert_eq!(
        entry.locator.as_deref(),
        Some(husk.private().as_path()),
        "the report names the locator the marker recorded"
    );
    assert!(!exists(&husk.public()));
}

// ===========================================================================
// (ii) The ownership proof holds
// ===========================================================================

/// `bound_husk_without_commit_record_reclaimed_private_then_public` — P3b–P5.
///
/// "The census reclaims the private half through the proof-token funnel, then
/// the public directory with the marker last." Both halves of that sentence are
/// asserted: that both are gone, and that the two funnels ran **in that order**.
#[test]
fn bound_husk_without_commit_record_reclaimed_private_then_public() {
    let fixture = Fixture::new("bound");
    let husk = Husk::at_p0(&fixture, "01BOUND0000000000000000000")
        .stage_marker()
        .publish_marker()
        .create_private()
        .publish_owner()
        .write_plan();
    assert!(exists(&husk.private().join(OWNER_RECORD)));
    assert!(!exists(&husk.private().join(COMMIT_RECORD)));

    let (report, seen) = fixture.run_census_observed();
    let entry = only(&report);

    assert_eq!(entry.outcome, RunDirOutcome::ReclaimedBothHalves);
    assert!(entry.outcome.deleted_a_private_half());
    assert!(!exists(&husk.private()), "the private half is gone");
    assert!(!exists(&husk.public()), "the public half is gone");

    let order: Vec<EffectSiteId> = seen
        .coverage()
        .iter()
        .filter(|seen| seen.phase == HookPhase::Before)
        .map(|seen| seen.site)
        .collect();
    assert_eq!(
        order,
        vec![
            EffectSiteId::RunDir(RunDirSite::RemovePrivateHusk),
            EffectSiteId::RunDir(RunDirSite::RemovePublicHusk),
        ],
        "the private half is deleted first, through the proof-token funnel, and the public \
         directory second — reversed, a kill between them leaves a private half no marker names \
         and no census can ever prove"
    );
}

// ===========================================================================
// (iii) Retained, and nothing private deleted
// ===========================================================================

/// `private_dir_without_owner_record_retained_and_reported` — P3a, **both
/// windows**.
///
/// "The private directory exists without an owner record — unprovable — so both
/// halves are retained and reported." The tree labels `stage_owner_record` P3a
/// and `publish_owner_record` P3b, so ST-19's P3a prefix spans two shapes: before
/// staging (the directory is empty) and after it (the directory holds
/// `owner.json.tmp`). The second is **not** content-free, and the creator
/// removes neither half in either, so both reach this census intact.
#[test]
fn private_dir_without_owner_record_retained_and_reported() {
    let fixture = Fixture::new("p3a");

    // Second window first, because it is the one that carries content and so
    // is the one `assert_retained`'s byte-identity claim can measure.
    let staged_id = "01P3ASTAGED000000000000000";
    let staged = Husk::at_p0(&fixture, staged_id)
        .stage_marker()
        .publish_marker()
        .create_private()
        .stage_owner();
    assert!(exists(&staged.private().join(OWNER_RECORD_STAGED)));
    assert!(!exists(&staged.private().join(OWNER_RECORD)));

    assert_retained(&fixture, staged_id, &RetainReason::OwnerRecordMissing);
    assert!(exists(&staged.private()), "the private half is retained");
    assert!(
        exists(&staged.private().join(OWNER_RECORD_STAGED)),
        "the staged record is what makes this window not content-free"
    );

    // First window: the empty private directory. Byte-identity over an empty
    // tree is vacuous, so this half asserts the directory itself survives and
    // that it is still empty.
    let empty_id = "01P3AEMPTY0000000000000000";
    let empty = Husk::at_p0(&fixture, empty_id)
        .stage_marker()
        .publish_marker()
        .create_private();
    let report = fixture.run_census();
    let entry = report.of(empty_id).expect("the empty P3a husk is reported");
    assert_eq!(
        entry.retain_reason(),
        Some(&RetainReason::OwnerRecordMissing),
        "{}",
        entry.describe()
    );
    assert!(exists(&empty.private()), "content-free is not deletable");
    assert!(tree_bytes(&empty.private()).is_empty());
    assert!(exists(&empty.public()));
}

/// `commit_record_present_without_committed_log_retained_and_reported` — P5b.
///
/// "`committed.json` exists, so both halves are retained and reported as
/// possibly committed with nothing deleted." The private half crossed the one
/// deletion boundary; the public log never got its first line.
#[test]
fn commit_record_present_without_committed_log_retained_and_reported() {
    let fixture = Fixture::new("p5b");
    let run_id = "01P5B000000000000000000000";
    let husk = Husk::at_p0(&fixture, run_id)
        .stage_marker()
        .publish_marker()
        .create_private()
        .publish_owner()
        .publish_commit_record();
    assert!(
        !exists(&husk.public().join(rundir::EVENT_LOG)),
        "P5b: the log has no committed first line because it has no line"
    );

    assert_retained(&fixture, run_id, &RetainReason::PossiblyCommitted);

    let report = fixture.run_census();
    assert_eq!(
        report.possibly_committed().len(),
        1,
        "the third of the three status sentences"
    );
    assert!(only(&report).is_possibly_committed());
}

/// `committed_run_downgraded_by_public_log_corruption_retains_private_half`.
///
/// The hostile downgrade: a run that reached P6, whose public first line was
/// then damaged, and whose marker "was re-published with agreeing fields by a
/// public-half writer". Everything an attacker controls — the marker, the log —
/// agrees; the private half's `committed.json` is what refuses, and it is the
/// only conjunct they cannot reach.
///
/// Distinct from the P5b row above: there the log does not exist, here it does
/// and its first line is a well-formed event that is not a `run_started`. Both
/// classify `Husk`, and neither may lose a private half.
#[test]
fn committed_run_downgraded_by_public_log_corruption_retains_private_half() {
    let fixture = Fixture::new("downgrade");
    let run_id = "01DOWNGRADE000000000000000";
    let husk = Husk::at_p0(&fixture, run_id)
        .create_private()
        .publish_owner()
        .publish_commit_record()
        .corrupt_log()
        // The re-published marker, last, with every field agreeing.
        .stage_marker()
        .publish_marker();
    assert!(exists(&husk.public().join(rundir::EVENT_LOG)));
    assert_eq!(
        rundir::classify_run_dir(&husk.public()),
        RunDirClass::Husk,
        "a log whose first line is not a valid run_started is not a committed run"
    );

    assert_retained(&fixture, run_id, &RetainReason::PossiblyCommitted);
    assert!(
        exists(&husk.private().join(COMMIT_RECORD)),
        "the commit record is what refused, and it is still there"
    );
}

/// `forged_marker_naming_foreign_run_never_deletes_private_half`.
///
/// A marker whose `run_id` names another run: the classic attack, a marker
/// dropped into a husk pointing at a live run's private half. Conjunct 2
/// refuses, and **nothing private is deleted on a basename check** — the husk
/// and the foreign private half both survive.
#[test]
fn forged_marker_naming_foreign_run_never_deletes_private_half() {
    let fixture = Fixture::new("forged");
    let run_id = "01FORGED000000000000000000";
    let victim = "01VICTIM000000000000000000";
    let control = "01CONTROL00000000000000000";

    // The victim: a live run, its own `run.lock` held, its private half
    // complete. Live because that is the attack — a forged marker aimed at a
    // half somebody is using — and because a victim whose own husk were
    // reclaimable would be deleted by its own row rather than by the forgery.
    let victim_husk = Husk::at_p0(&fixture, victim)
        .stage_marker()
        .publish_marker()
        .create_private()
        .publish_owner();
    let victim_private = victim_husk.private();
    let victim_before = tree_bytes(&victim_private);
    let victim_lock = RunLock::acquire(&victim_husk.public()).expect("the victim is live");

    // The control: an ordinary bare husk. Without it every assertion below
    // would pass against a census that refused everything.
    Husk::at_p0(&fixture, control);

    // The forgery: a husk whose marker names the victim and points at the
    // victim's private half.
    let mut forged = Husk::at_p0(&fixture, run_id);
    forged.marker.run_id = victim.to_owned();
    forged.marker.private_dir = victim_private.to_string_lossy().into_owned();
    let forged = forged.stage_marker().publish_marker().create_private();
    rundir::write_plan(&forged.private(), b"residue\n", &mut rundir::NoHooks).expect("residue");
    let forged_before = tree_bytes(&forged.private());

    let report = fixture.run_census();

    let entry = report.of(run_id).expect("the forged husk is reported");
    assert_eq!(
        entry.retain_reason(),
        Some(&RetainReason::MarkerRunIdMismatch {
            recorded: victim.to_owned(),
            directory: run_id.to_owned(),
        }),
        "{}",
        entry.describe()
    );
    assert_eq!(
        entry.locator.as_deref(),
        Some(victim_private.as_path()),
        "the report names the locator the forgery recorded, which is what makes it readable \
         as an attack"
    );
    assert_eq!(
        tree_bytes(&victim_private),
        victim_before,
        "the victim's private half must be byte-identical: a forged marker never authorises a \
         deletion of somebody else's half"
    );
    assert_eq!(
        tree_bytes(&forged.private()),
        forged_before,
        "and neither does it authorise a deletion of its own"
    );
    assert!(exists(&forged.public()));
    assert_eq!(
        report.of(victim).expect("the victim is censused").outcome,
        RunDirOutcome::Skipped,
        "a live run is skipped, whatever a husk beside it claims about its private half"
    );
    assert_eq!(
        report.of(control).expect("the control is censused").outcome,
        RunDirOutcome::ReclaimedPublicOnly(UnboundShape::Bare),
        "the control: this census did reclaim, so the retentions above are decisions"
    );
    drop(victim_lock);
}

/// `copied_husk_from_other_repository_retained_repo_key_mismatch`.
///
/// Conjunct 3: "a directory copied from another repository". The husk is
/// otherwise perfect — the locator resolves, the owner record agrees with the
/// marker on every field — and the only disagreement is with *this* repository.
#[test]
fn copied_husk_from_other_repository_retained_repo_key_mismatch() {
    let fixture = Fixture::new("copied");
    let run_id = "01COPIED000000000000000000";
    let foreign = RepoKey::v1(Path::new("/somewhere/else/.git"));

    let mut husk = Husk::at_p0(&fixture, run_id);
    husk.marker.repo_key = foreign.as_str().to_owned();
    husk.owner.repo_key = foreign.as_str().to_owned();
    let _husk = husk
        .stage_marker()
        .publish_marker()
        .create_private()
        .publish_owner();

    assert_retained(
        &fixture,
        run_id,
        &RetainReason::MarkerRepoKeyMismatch {
            recorded: foreign.as_str().to_owned(),
            expected: fixture.repo_key.as_str().to_owned(),
        },
    );
}

/// `runner_digest_mismatch_retained`.
///
/// Conjunct 11: `sha256(owner.runner)` must equal the marker's
/// `runner_policy_sha256`. The two records are written at P1 and P3b by the same
/// creator, so a disagreement means one of them was rewritten.
#[test]
fn runner_digest_mismatch_retained() {
    let fixture = Fixture::new("digest");
    let run_id = "01DIGEST000000000000000000";

    let mut husk = Husk::at_p0(&fixture, run_id);
    let other = another_policy();
    let recorded = runner_policy_sha256(&other);
    husk.owner.runner = other;
    let _husk = husk
        .stage_marker()
        .publish_marker()
        .create_private()
        .publish_owner();

    assert_retained(
        &fixture,
        run_id,
        &RetainReason::OwnerRecordDisagrees {
            field: OwnerField::RunnerDigest,
            recorded,
            expected: runner_policy_sha256(&host_policy()),
        },
    );
}

/// `locator_outside_authorized_private_root_retained`.
///
/// Conjunct 5 is an **equality** with `<R>/runs/<basename>`, not a containment
/// test. The locator here resolves to a real directory carrying a real owner
/// record — outside `R` it is still somebody's private half, and the census
/// deletes nothing it cannot place inside the root it was authorized for.
#[test]
fn locator_outside_authorized_private_root_retained() {
    let fixture = Fixture::new("outside");
    let run_id = "01OUTSIDE00000000000000000";
    let elsewhere = fixture.root.join("elsewhere").join("runs").join(run_id);
    rundir::create_private_dir(&elsewhere, &mut rundir::NoHooks).expect("a foreign private half");
    let elsewhere = fs::canonicalize(&elsewhere).expect("canonical");

    let mut husk = Husk::at_p0(&fixture, run_id);
    husk.marker.private_dir = elsewhere.to_string_lossy().into_owned();
    let husk = husk.stage_marker().publish_marker();
    rundir::stage_owner_record(&elsewhere, &husk.owner, &mut rundir::NoHooks).expect("staged");
    rundir::publish_owner_record(&elsewhere, &mut rundir::NoHooks).expect("the owner record");

    let before = tree_bytes(&elsewhere);
    assert!(!before.is_empty());

    let report = fixture.run_census();
    let entry = only(&report);

    assert_eq!(
        entry.retain_reason(),
        Some(&RetainReason::LocatorOutsideAuthorizedRoot {
            locator: elsewhere.clone(),
            expected: fs::canonicalize(fixture.private_root.join("runs"))
                .expect("canonical runs")
                .join(run_id),
        }),
        "{}",
        entry.describe()
    );
    assert_eq!(
        entry.locator.as_deref(),
        Some(elsewhere.as_path()),
        "the locator is reported so an operator can see where it pointed"
    );
    assert_eq!(
        tree_bytes(&elsewhere),
        before,
        "the foreign private half must be byte-identical"
    );
    assert!(exists(&husk.public()));
}

/// Every retention reason, driven through the census's retain arm.
///
/// `RetainReason::KINDS` is the closed set, and this asserts the arm is
/// **reason-agnostic**: a future variant that fell through to a reclaim would
/// fail here rather than wait for someone to write its own row. It is also the
/// only place the reparse-point kind meets the census on a machine where the
/// link cannot be planted.
#[test]
fn every_retain_reason_kind_deletes_nothing() {
    let fixture = Fixture::new("all-reasons");
    let run_id = "01ALLREASONS00000000000000";
    let husk = Husk::at_p0(&fixture, run_id)
        .stage_marker()
        .publish_marker()
        .create_private()
        .publish_owner()
        .publish_commit_record();
    let before = tree_bytes(&husk.private());
    let public_before = tree_bytes(&husk.public());

    let mut kinds = Vec::new();
    for reason in every_retain_reason() {
        let harness = Arc::new(Mutex::new(HookHarness::new()));
        let mut hooks = rundir::HarnessHooks::new(Arc::clone(&harness));
        let outcome = apply(&mut hooks, &husk.public(), Planned::Retain(reason.clone()));
        assert_eq!(outcome, RunDirOutcome::Retained(reason.clone()));
        assert!(!outcome.reclaimed_anything());
        assert!(!outcome.deleted_a_private_half());
        assert_eq!(
            harness.lock().expect("harness").executions(),
            0,
            "{} reached a funnel",
            reason.kind()
        );
        kinds.push(reason.kind());
    }

    assert_eq!(
        kinds,
        RetainReason::KINDS,
        "the table must cover the closed set, in its order"
    );
    assert_eq!(tree_bytes(&husk.private()), before);
    assert_eq!(tree_bytes(&husk.public()), public_before);
}

/// One value per [`RetainReason::KINDS`] entry, in that order.
fn every_retain_reason() -> Vec<RetainReason> {
    vec![
        RetainReason::MarkerUnparseable,
        RetainReason::MarkerRunIdMismatch {
            recorded: "a".to_owned(),
            directory: "b".to_owned(),
        },
        RetainReason::MarkerRepoKeyMismatch {
            recorded: "a".to_owned(),
            expected: "b".to_owned(),
        },
        RetainReason::LocatorOutsideAuthorizedRoot {
            locator: PathBuf::from("a"),
            expected: PathBuf::from("b"),
        },
        RetainReason::LocatorThroughReparsePoint {
            component: PathBuf::from("a"),
        },
        RetainReason::LocatorUnreadable {
            locator: PathBuf::from("a"),
            detail: "b".to_owned(),
        },
        RetainReason::OwnerRecordMissing,
        RetainReason::OwnerRecordUnparseable,
        RetainReason::OwnerRecordDisagrees {
            field: OwnerField::RunId,
            recorded: "a".to_owned(),
            expected: "b".to_owned(),
        },
        RetainReason::MarkerlessWithContent,
        RetainReason::PublicDirUnreadable {
            detail: "a".to_owned(),
        },
        RetainReason::PossiblyCommitted,
        RetainReason::ClassificationIncomplete,
    ]
}

/// A directory `classify_run_dir` could not finish observing is **retained**,
/// and the reclaim path that would otherwise have deleted both its halves
/// deletes nothing (`SWEEP-CLASSIFY-001`).
///
/// **One directory, two classifications, and the control is the second half of
/// the same test.** The fixture is a husk at P3b — marker published, private
/// half created, owner record published, no commit record — which is exactly
/// the shape the ownership proof answers `Proven` for, so the census reclaims
/// *both halves* of it. Classified `Indeterminate` it is retained byte for
/// byte; classified `Husk` the same directory is destroyed. Without the second
/// half, "nothing was deleted" is also what a fixture nothing could delete
/// answers, and that is the shape of assertion the finding says PR #137's own
/// test had.
///
/// **Why the class is supplied rather than produced.** No directory a test here
/// can build classifies `Indeterminate`: the class exists for a read a signal
/// interrupted, and nothing in this suite arranges a signal — a fixture's
/// `events.jsonl` is an ordinary regular file whose reads deliver bytes or end.
/// The interrupting source itself is measured over a `Read` fixture in
/// `rundir::tests`. `scan` is one call to `scan_classified` with the class it
/// read, so this drives every part of the census's decision except that single
/// line.
#[test]
fn a_directory_the_probe_could_not_classify_is_retained_and_both_halves_survive() {
    let fixture = Fixture::new("unclassified");
    let run_id = "01UNCLASSIFIED000000000000";
    let husk = Husk::at_p0(&fixture, run_id)
        .stage_marker()
        .publish_marker()
        .create_private()
        .publish_owner();
    let public = husk.public();
    let private = husk.private();
    let private_before = tree_bytes(&private);
    let public_before = tree_bytes(&public);
    assert!(
        !private_before.is_empty(),
        "the private half must really be on disk, or the retention below measures nothing"
    );

    let harness = Arc::new(Mutex::new(HookHarness::new()));
    let mut hooks = rundir::HarnessHooks::new(Arc::clone(&harness));
    let scanned = scan_classified(
        run_id,
        public.clone(),
        RunDirClass::Indeterminate,
        &fixture.inputs(),
        None,
    );
    assert_eq!(scanned.class, RunDirClass::Indeterminate);
    assert!(
        matches!(
            scanned.plan,
            Planned::Retain(RetainReason::ClassificationIncomplete)
        ),
        "the plan must be a retention, and it must name why: {:?}",
        scanned.plan
    );
    assert!(
        scanned.locator.is_none(),
        "the marker is not read: a locator is a claim about a private half, and this \
         directory's own log is what could not be read"
    );

    let outcome = apply(&mut hooks, &public, scanned.plan);
    assert_eq!(
        outcome,
        RunDirOutcome::Retained(RetainReason::ClassificationIncomplete)
    );
    assert!(!outcome.reclaimed_anything());
    assert!(!outcome.deleted_a_private_half());
    assert!(
        !outcome.may_have_deleted_a_private_half(),
        "not even the weak form: nothing on this path can have touched a private half"
    );
    assert_eq!(
        harness.lock().expect("harness").executions(),
        0,
        "the retain arm reaches no funnel at all, so nothing can be deleted by it"
    );
    assert_eq!(
        tree_bytes(&private),
        private_before,
        "the private half must be byte-identical afterwards"
    );
    assert_eq!(
        tree_bytes(&public),
        public_before,
        "the public half must be byte-identical afterwards"
    );

    // The control. The same directory, the same census, the same funnel — only
    // the classification differs, and this one is destroyed.
    let scanned = scan_classified(
        run_id,
        public.clone(),
        RunDirClass::Husk,
        &fixture.inputs(),
        None,
    );
    assert!(
        matches!(scanned.plan, Planned::ReclaimBothHalves(_)),
        "the fixture is reclaimable as a husk, or the retention above is not the reason \
         it survived: {:?}",
        scanned.plan
    );
    let outcome = apply(&mut rundir::NoHooks, &public, scanned.plan);
    assert_eq!(outcome, RunDirOutcome::ReclaimedBothHalves);
    assert!(
        !exists(&private),
        "the control must really delete the private half"
    );
    assert!(
        !exists(&public),
        "the control must really delete the public half"
    );
}

/// `owner_record_disagreement_retained`.
///
/// Conjunct 8: the owner record must record this husk's **canonical** public
/// path. A record naming another directory means the two halves do not agree
/// about which husk owns which private half, and no census picks a winner.
#[test]
fn owner_record_disagreement_retained() {
    let fixture = Fixture::new("disagree");
    let run_id = "01DISAGREE0000000000000000";

    let mut husk = Husk::at_p0(&fixture, run_id);
    let wrong = fixture.public("01SOMEOTHERRUN000000000000");
    husk.owner.public_dir = wrong.to_string_lossy().into_owned();
    let _husk = husk
        .stage_marker()
        .publish_marker()
        .create_private()
        .publish_owner();

    assert_retained(
        &fixture,
        run_id,
        &RetainReason::OwnerRecordDisagrees {
            field: OwnerField::PublicDir,
            recorded: wrong.to_string_lossy().into_owned(),
            expected: fs::canonicalize(fixture.public(run_id))
                .expect("canonical")
                .to_string_lossy()
                .into_owned(),
        },
    );
}

/// `markerless_husk_with_content_retained`.
///
/// "A marker-less husk carrying run-scoped content" is retained, not reclaimed:
/// content with no marker to bind it is content nothing can prove is unowned.
/// The contrast with `bare_directory_reclaimed` is the whole row — same absence
/// of a marker, opposite answer, and the difference is one file.
#[test]
fn markerless_husk_with_content_retained() {
    let fixture = Fixture::new("markerless");
    let run_id = "01MARKERLESS00000000000000";
    let husk = Husk::at_p0(&fixture, run_id).write_plan();
    assert!(!exists(&husk.public().join(MARKER)));
    // A private half planted beside it, so byte-identity has something to
    // measure and so the row is not weaker than the ones around it.
    let husk = husk.create_private().publish_owner();

    assert_retained(&fixture, run_id, &RetainReason::MarkerlessWithContent);
    assert!(
        exists(&husk.public().join(rundir::PLAN)),
        "the content that made it markerless-with-content is still there"
    );
}

/// `malformed_marker_retained_locator_reported`.
///
/// The marker is present and readable and is **not** a marker. Conjunct 1
/// refuses, and the locator it would have named is unknowable: `husk_report`
/// and this census parse the same marker with the same strict parse — there is
/// one classifier — so there is no lenient second read to guess with. What the
/// report carries instead is the husk's own location, which is what an operator
/// needs to go and look.
///
/// Reporting `None` rather than a guess is asserted, not merely observed: a
/// census that invented a locator from the directory name would name
/// `<R>/runs/<basename>` — the very path the proof refused to bind — and an
/// operator reading the report would believe the two halves were paired.
#[test]
fn malformed_marker_retained_locator_reported() {
    let fixture = Fixture::new("malformed");
    let run_id = "01MALFORMED000000000000000";
    let husk = Husk::at_p0(&fixture, run_id)
        .create_private()
        .publish_owner();
    // A `.creating` holding well-formed JSON that is not a `CreatingMarker`.
    // `CreatingMarker` is `deny_unknown_fields`, so an event line fails to
    // parse as one. The `Event` funnel is the only writer in this tree that
    // takes a caller-supplied path, and a topology module may name no raw `fs`
    // primitive even in a fixture.
    append_line(&husk.public().join(MARKER), run_started(run_id));
    assert!(exists(&husk.public().join(MARKER)));

    assert_retained(&fixture, run_id, &RetainReason::MarkerUnparseable);

    let report = fixture.run_census();
    let entry = only(&report);
    assert_eq!(
        entry.locator, None,
        "an unparseable marker names no target this census is entitled to believe"
    );
    assert_eq!(
        entry.public,
        fixture.public(run_id),
        "so the husk's own location is what the report carries"
    );
    assert!(
        entry
            .describe()
            .contains(&format!("{}", entry.public.display())),
        "and the sentence an operator reads names it: {}",
        entry.describe()
    );
}

// ===========================================================================
// The lock, and the committed directories
// ===========================================================================

/// `locked_husk_skipped`.
///
/// "A Husk with a held `run.lock` is skipped (defense in depth; under the
/// worktree lock no live creator can exist in this worktree)." The husk here is
/// otherwise fully provable — without the lock it would be reclaimed, both
/// halves — so the lock is the only thing the assertion can be measuring.
#[test]
fn locked_husk_skipped() {
    let fixture = Fixture::new("locked");
    let run_id = "01LOCKED000000000000000000";
    let husk = Husk::at_p0(&fixture, run_id)
        .stage_marker()
        .publish_marker()
        .create_private()
        .publish_owner();
    let before = tree_bytes(&husk.private());

    let lock = RunLock::acquire(&husk.public()).expect("the run lock");
    assert!(rundir::is_running(&husk.public()));

    let report = fixture.run_census();
    let entry = only(&report);

    assert_eq!(entry.outcome, RunDirOutcome::Skipped);
    assert_eq!(report.skipped().len(), 1);
    assert!(exists(&husk.public()), "the public half is untouched");
    assert_eq!(
        tree_bytes(&husk.private()),
        before,
        "and so is the private half"
    );

    drop(lock);

    // The control: the same husk, the same census, the lock free. Without this
    // half the test would pass against a census that skipped everything.
    let report = fixture.run_census();
    assert_eq!(only(&report).outcome, RunDirOutcome::ReclaimedBothHalves);
    assert!(!exists(&husk.private()));
    assert!(!exists(&husk.public()));
}

/// `committed_run_with_stale_marker_repaired_by_census_when_lock_free`.
///
/// "A Committed directory still carrying `.creating` or `.creating.tmp` (kill
/// after `run_started` before marker removal …) has the stale marker removed
/// when its `run.lock` is free". The run itself is not a husk and nothing about
/// it is reclaimed: the repair is the marker and only the marker.
#[test]
fn committed_run_with_stale_marker_repaired_by_census_when_lock_free() {
    let fixture = Fixture::new("stale-marker");
    let run_id = "01STALE0000000000000000000";
    let husk = Husk::at_p0(&fixture, run_id)
        .stage_marker()
        .publish_marker()
        .create_private()
        .publish_owner()
        .publish_commit_record()
        .commit_log();
    assert_eq!(
        rundir::classify_run_dir(&husk.public()),
        RunDirClass::Committed
    );
    let private_before = tree_bytes(&husk.private());
    let log_before = fs::read(husk.public().join(rundir::EVENT_LOG)).expect("the log");

    let report = fixture.run_census();
    let entry = only(&report);

    assert_eq!(entry.outcome, RunDirOutcome::RepairedStaleMarker);
    assert_eq!(entry.class, RunDirClass::Committed);
    assert_eq!(report.repaired().len(), 1);
    assert!(
        !exists(&husk.public().join(MARKER)),
        "the stale marker is gone"
    );
    assert!(!exists(&husk.public().join(MARKER_STAGED)));
    assert!(exists(&husk.public()), "the run is not a husk");
    assert_eq!(
        fs::read(husk.public().join(rundir::EVENT_LOG)).expect("the log"),
        log_before,
        "the log is untouched"
    );
    assert_eq!(
        tree_bytes(&husk.private()),
        private_before,
        "and so is the private half, commit record included"
    );

    // Idempotent: a second census finds nothing to repair.
    let report = fixture.run_census();
    assert_eq!(only(&report).outcome, RunDirOutcome::Committed);

    // **Both spellings.** The packet says "still carrying `.creating` **or**
    // `.creating.tmp`", which is a kill between staging the marker and
    // publishing it, on a run that later committed. A repair that only knew the
    // published spelling would leave this one for ever, and the run's directory
    // would carry creation residue no reader ever removes.
    let staged_id = "01STALESTAGED00000000000000";
    let staged_id = &staged_id[..26];
    let staged = Husk::at_p0(&fixture, staged_id).stage_marker().commit_log();
    assert!(exists(&staged.public().join(MARKER_STAGED)));
    assert_eq!(
        rundir::classify_run_dir(&staged.public()),
        RunDirClass::Committed
    );

    let report = fixture.run_census();
    assert_eq!(
        report
            .of(staged_id)
            .expect("the staged-marker run is censused")
            .outcome,
        RunDirOutcome::RepairedStaleMarker,
    );
    assert!(!exists(&staged.public().join(MARKER_STAGED)));
    assert!(exists(&staged.public().join(rundir::EVENT_LOG)));
}

/// A committed run whose `run.lock` is held is skipped — "otherwise its live
/// owner removes it in recovery step (a)" — **unless the owner is this
/// process**, which is that step.
///
/// Both halves in one test because the pair is the claim: the same directory,
/// the same lock, and the answer turns only on whether this census is the
/// owner's own recovery.
#[test]
fn a_live_owners_stale_marker_is_removed_by_the_owner_and_by_nobody_else() {
    let fixture = Fixture::new("own-marker");
    let run_id = "01OWN000000000000000000000";
    let husk = Husk::at_p0(&fixture, run_id)
        .stage_marker()
        .publish_marker()
        .create_private()
        .publish_owner()
        .publish_commit_record()
        .commit_log();

    let lock = RunLock::acquire(&husk.public()).expect("the run lock");

    // Another process's census, with the lock held: skipped.
    let report = fixture.run_census_owning(None);
    assert_eq!(only(&report).outcome, RunDirOutcome::Skipped);
    assert!(exists(&husk.public().join(MARKER)));

    // The owner's own census — recovery step (a1) — removes it.
    let report = fixture.run_census_owning(Some(run_id));
    assert_eq!(only(&report).outcome, RunDirOutcome::RepairedStaleMarker);
    assert!(!exists(&husk.public().join(MARKER)));

    drop(lock);
}

/// A resume never reclaims the run it is resuming, even if that run's log has
/// been damaged into a husk under it.
///
/// The own-run exception licenses the marker repair and nothing else. The husk
/// arms are gated on the lock alone, and a resume holds its own run's lock, so
/// the exception cannot reach them. Worth a row of its own: the alternative
/// reading — "the owner may act on its own directory" — deletes the private half
/// of the run the command is in the middle of resuming.
#[test]
fn a_resume_never_reclaims_its_own_run_even_when_its_log_is_damaged() {
    let fixture = Fixture::new("own-husk");
    let run_id = "01OWNHUSK00000000000000000";
    let husk = Husk::at_p0(&fixture, run_id)
        .stage_marker()
        .publish_marker()
        .create_private()
        .publish_owner();
    let before = tree_bytes(&husk.private());
    assert_eq!(rundir::classify_run_dir(&husk.public()), RunDirClass::Husk);

    let lock = RunLock::acquire(&husk.public()).expect("the run lock");
    let report = fixture.run_census_owning(Some(run_id));

    assert_eq!(only(&report).outcome, RunDirOutcome::Skipped);
    assert!(exists(&husk.public()));
    assert_eq!(tree_bytes(&husk.private()), before);
    drop(lock);
}

/// A committed run with no stale marker is reported and left alone.
///
/// The census's answer is total over the runs directory, so a run it does
/// nothing to is still an entry — otherwise "every entry is classified" would be
/// unmeasurable from the report.
#[test]
fn a_committed_run_without_a_marker_is_reported_and_untouched() {
    let fixture = Fixture::new("committed");
    let run_id = "01COMMITTED000000000000000";
    let husk = Husk::at_p0(&fixture, run_id)
        .create_private()
        .publish_owner()
        .publish_commit_record()
        .commit_log();
    let public_before = tree_bytes(&husk.public());
    let private_before = tree_bytes(&husk.private());

    let (report, seen) = fixture.run_census_observed();

    assert_eq!(only(&report).outcome, RunDirOutcome::Committed);
    assert_eq!(only(&report).class, RunDirClass::Committed);
    assert_eq!(seen.executions(), 0, "no funnel runs for a committed run");
    assert_eq!(tree_bytes(&husk.public()), public_before);
    assert_eq!(tree_bytes(&husk.private()), private_before);
}
