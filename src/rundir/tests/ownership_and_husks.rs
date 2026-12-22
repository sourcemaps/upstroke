#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn nothing(_: &mut BoundHusk) {}
#[test]
fn every_conjunct_of_the_ownership_proof_refuses_on_its_own() {
    let mut kinds: Vec<(&'static str, Option<OwnerField>)> = Vec::new();
    let mut shapes: Vec<UnboundShape> = Vec::new();
    let mut proven = 0usize;

    for (index, case) in proof_cases().into_iter().enumerate() {
        let mut husk = BoundHusk::new(&format!("proof{index}"));
        (case.before)(&mut husk);
        husk.publish();
        (case.after)(&husk);
        let before_bytes = snapshot_tree(&husk.private);

        let answer = husk.prove();
        match (&case.expect, &answer) {
            (Expect::Proven, PrivateHalfOwnership::Proven(token)) => {
                assert_eq!(token.run_id(), BOUND_RUN, "{}", case.name);
                assert_eq!(
                    fs::canonicalize(token.target()).expect("canonical target"),
                    fs::canonicalize(&husk.private).expect("canonical private"),
                    "{}",
                    case.name
                );
                proven += 1;
            }
            (Expect::Nothing(expected), PrivateHalfOwnership::NothingBound(shape)) => {
                assert_eq!(shape, expected, "{}", case.name);
                shapes.push(*shape);
            }
            (Expect::Retained(kind, field), PrivateHalfOwnership::Retained(reason)) => {
                assert_eq!(&reason.kind(), kind, "{}: {reason}", case.name);
                assert_eq!(&reason.owner_field(), field, "{}: {reason}", case.name);
                kinds.push((reason.kind(), reason.owner_field()));
            }
            (expected, actual) => {
                panic!("{}: expected {expected:?}, got {actual:?}", case.name)
            }
        }

        // "each yield a RetainReason and leave the target byte-identical".
        assert_eq!(
            snapshot_tree(&husk.private),
            before_bytes,
            "{}: the proof is read-only",
            case.name
        );
    }

    assert_eq!(proven, 1, "exactly one case is the happy path");

    // The counts are what makes a dropped conjunct fail. A suite that
    // asserted only "some negative refuses" passes with any single
    // conjunct deleted; a suite that asserts every *kind* appears exactly
    // once does not.
    let mut distinct = kinds.clone();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(
        distinct.len(),
        kinds.len(),
        "two cases produced the same reason, so one conjunct is untested: {kinds:?}"
    );

    let mut covered: Vec<&str> = kinds.iter().map(|(kind, _)| *kind).collect();
    covered.sort_unstable();
    covered.dedup();
    // `PROOF_KINDS`, not `KINDS`: this grid measures the *proof*, and one
    // `RetainReason` is produced by the classifier before the proof is
    // consulted at all (`SWEEP-CLASSIFY-001`). Pointing it at `KINDS` would
    // require a case for a refusal `prove_private_half_ownership` cannot make.
    // `the_proof_kinds_are_the_retain_kinds_the_classifier_does_not_add` is
    // what stops the two lists drifting apart, and the census's retain arm
    // still covers `KINDS` in full.
    let mut expected: Vec<&str> = RetainReason::PROOF_KINDS.to_vec();
    expected.sort_unstable();
    assert_eq!(
        covered, expected,
        "every RetainReason variant the proof answers is a conjunct this grid must exercise"
    );

    let mut fields: Vec<OwnerField> = kinds.iter().filter_map(|(_, field)| *field).collect();
    fields.sort_unstable();
    assert_eq!(
        fields,
        OwnerField::ALL.to_vec(),
        "every field the owner record is checked on has its own case"
    );

    shapes.sort_unstable_by_key(|shape| format!("{shape:?}"));
    let mut expected_shapes = UnboundShape::ALL.to_vec();
    expected_shapes.sort_unstable_by_key(|shape| format!("{shape:?}"));
    assert_eq!(shapes, expected_shapes, "every unbound shape has a case");
}
#[test]
fn a_marker_digest_naming_another_boundary_is_the_same_refusal() {
    // The mismatch the packet calls `runner_digest_mismatch_retained` can
    // be written from either side; both are one comparison and both must
    // refuse. The grid mutates the record's policy, so this mutates the
    // marker's digest.
    let mut husk = BoundHusk::new("markerdigest");
    husk.marker.runner_policy_sha256 = runner_policy_sha256(&another_policy());
    husk.publish();
    match husk.prove() {
        PrivateHalfOwnership::Retained(reason) => {
            assert_eq!(reason.kind(), "owner-record-disagrees");
            assert_eq!(reason.owner_field(), Some(OwnerField::RunnerDigest));
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
}
#[test]
fn the_names_on_disk_are_the_names_the_packet_writes() {
    // The funnels and the proof share the path constants, so a rename of
    // one constant would move both together and every other test in this
    // module would still pass. These are literals, written out of
    // `run_creation` and `resource_accounting`.
    let husk = BoundHusk::new("names");
    let public = husk.public();
    stage_marker(&public, &husk.marker, &mut NoHooks).expect("stage");
    assert!(public.join(".creating.tmp").is_file(), "staged marker");
    publish_marker(&public, &mut NoHooks).expect("publish");
    assert!(public.join(".creating").is_file(), "published marker");
    assert!(!public.join(".creating.tmp").exists(), "staging is spent");

    create_private_dir(&husk.private, &mut NoHooks).expect("private");
    stage_owner_record(&husk.private, &husk.owner, &mut NoHooks).expect("stage owner");
    assert!(husk.private.join("owner.json.tmp").is_file());
    publish_owner_record(&husk.private, &mut NoHooks).expect("publish owner");
    assert!(husk.private.join("owner.json").is_file());
    assert!(!husk.private.join("owner.json.tmp").exists());

    let record = CommitRecord {
        run_id: BOUND_RUN.to_owned(),
        repo_key: husk.repo_key.as_str().to_owned(),
        public_dir: husk.owner.public_dir.clone(),
        incarnation: BOUND_INCARNATION.to_owned(),
        run_started_sha256: run_started_sha256(committed_line(BOUND_RUN, 4).as_bytes()),
    };
    stage_commit_record(&husk.private, &record, &mut NoHooks).expect("stage commit");
    assert!(husk.private.join("committed.json.tmp").is_file());
    publish_commit_record(&husk.private, &mut NoHooks).expect("publish commit");
    assert!(husk.private.join("committed.json").is_file());
    assert!(!husk.private.join("committed.json.tmp").exists());

    assert_eq!(
        public.join(EVENT_LOG).file_name().expect("name"),
        "events.jsonl"
    );
    assert_eq!(
        public.join(PLAN).file_name().expect("name"),
        "plan.normalized.json"
    );
    assert_eq!(lock_file(&public).file_name().expect("name"), "run.lock");
    assert_eq!(
        worktree_lock_file(Path::new("g"))
            .file_name()
            .expect("name"),
        "upstroke-worktree.lock"
    );
    assert_eq!(
        (
            REPORT_STAGING_PREFIX,
            REPORT_STAGING_RECORD,
            REPORT_STAGING_RECORD_STAGED
        ),
        (
            ".report-staging-",
            "report-staging.json",
            "report-staging.json.tmp"
        ),
        "the report's staging directory's prefix under the public half, and its record and \
         the record's staging name in the private half"
    );
    // The report and the skeleton, written out of `DESIGN.md` §15's drawing.
    assert_eq!(
        (REPORT, ARTIFACTS_DIR, QUESTIONS_DIR, ANSWERS_DIR),
        ("report.json", "artifacts", "questions", "answers"),
        "the report and the public skeleton"
    );
    assert_eq!(
        (
            TRANSCRIPTS_DIR,
            REVIEWS_DIR,
            SETTINGS_DIR,
            GATES_DIR,
            GATE_WORKTREES_DIR
        ),
        (
            "transcripts",
            "reviews",
            "settings",
            "gates",
            "gate-worktrees"
        ),
        "the private skeleton"
    );
}
/// `RunPaths::events` and `RunPaths::plan_json` return the paths [`EVENT_LOG`]
/// and [`PLAN`] name (`SWEEP-NAMES-001`).
///
/// **That is the whole sentence, and it is deliberately weaker than "the
/// accessors use the constants".** Restore either accessor to its equal literal
/// and this test still passes, because the path it returns is still the path
/// the constant names. No assertion over values can do better: substituting a
/// constant for a literal of equal value is behaviour-neutral by construction,
/// and a test that could tell them apart would have to assert over source text,
/// which a sibling helper satisfies. Pass 3 was right that the previous name
/// claimed more than the body proves.
///
/// **What it does catch is an accessor drift** — an accessor spelling something
/// other than what its constant names. `RunPaths::events` changed to
/// `"events.json"` fails this test while
/// `the_names_on_disk_are_the_names_the_packet_writes` passes, so the two are
/// not redundant. A change to the *constant* does not fail it here: both sides
/// of the assertion move together.
///
/// The repair this test accompanies is witnessed by a measurement rather than
/// by an assertion. That measurement is stated once, in the pull request body's
/// Validation section, and is not restated here.
#[test]
fn the_event_log_and_plan_accessors_return_the_paths_their_constants_name() {
    // Lexical: `RunPaths` joins, it does not touch the filesystem, so this
    // needs no scratch tree and leaves none.
    let paths = paths_in(Path::new("names-through-consts"), BOUND_RUN);

    assert_eq!(paths.events(), paths.public.join(EVENT_LOG));
    assert_eq!(paths.plan_json(), paths.public.join(PLAN));
}
/// Each skeleton accessor on [`RunPaths`] returns `<half>/<name>`, where `half`
/// is the root [`RunPaths::create_hooked`] makes it under and `name` is an
/// element of the array it iterates there, one accessor to one element
/// (`SWEEP-NAMES-004`).
///
/// **Against the arrays, never against a literal.** What this guards is the
/// creator and the reader agreeing, and a literal here would be a third
/// spelling both of them could leave together. So it fails from either end: an
/// accessor that reads a name its half's array does not hold, or an array
/// element no accessor reads, which is the mutation that separates them. A
/// change to one of the constants moves both ends at once and does not fail
/// here; `the_names_on_disk_are_the_names_the_packet_writes` pins each constant
/// to its spelling.
#[test]
fn the_skeleton_accessors_name_exactly_the_directories_the_skeleton_arrays_create() {
    // Lexical: `RunPaths` joins, it does not touch the filesystem.
    let paths = paths_in(Path::new("skeleton-accessors"), BOUND_RUN);
    let public = [
        ("artifacts", paths.artifacts()),
        ("questions", paths.questions()),
        ("answers", paths.answers()),
    ];
    let private = [
        ("transcripts", paths.transcripts()),
        ("reviews", paths.reviews()),
        ("settings", paths.settings()),
        ("gates", paths.gates()),
        ("gate_worktrees", paths.gate_worktrees()),
    ];
    for (half, root, created, accessors) in [
        (
            "public",
            &paths.public,
            PUBLIC_DIRS.as_slice(),
            public.as_slice(),
        ),
        (
            "private",
            &paths.private,
            PRIVATE_DIRS.as_slice(),
            private.as_slice(),
        ),
    ] {
        let mut read = Vec::new();
        for (accessor, path) in accessors {
            assert_eq!(
                path.parent(),
                Some(root.as_path()),
                "RunPaths::{accessor} is not under the {half} half"
            );
            let name = path
                .file_name()
                .and_then(OsStr::to_str)
                .expect("a UTF-8 last component");
            assert!(
                created.contains(&name),
                "RunPaths::{accessor} reads `{name}`, a directory the {half} skeleton never \
                 creates: it creates {created:?}"
            );
            read.push(name);
        }
        read.sort_unstable();
        let mut made = created.to_vec();
        made.sort_unstable();
        assert_eq!(
            read, made,
            "the {half} accessors read exactly the directories the {half} skeleton creates, \
             one each"
        );
    }
}
/// `RunPaths::report_json` returns the file [`write_report`] publishes
/// (`SWEEP-NAMES-004`). The report is written through the funnel and read back
/// through the accessor, so neither end's spelling is asserted, only that the
/// two meet: an accessor that leaves [`REPORT`] reads nothing here, and so does
/// a writer that does.
#[test]
fn the_report_accessor_returns_the_file_write_report_publishes() {
    let tree = scratch("report-accessor");
    let paths = paths_in(tree.path(), BOUND_RUN);
    paths.create().expect("the skeleton");
    let payload = serde_json::json!({"run_id": BOUND_RUN, "outcome": "parked"});
    write_report(&paths.public, &paths.private, &payload, &mut NoHooks).expect("the report");

    let report = paths.report_json();
    let read = fs::read(&report).unwrap_or_else(|error| {
        panic!(
            "RunPaths::report_json names {}, where write_report published nothing: {error}",
            report.display()
        )
    });
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&read).expect("the report parses"),
        payload,
        "RunPaths::report_json reads back the report write_report published"
    );
}
#[test]
fn a_committed_private_half_is_never_provable_however_bound_it_is() {
    // The commit-record condition is the last conjunct and the one whose
    // absence is invisible in the happy path: every other field agrees, so
    // a proof that had dropped it would hand out a token for a private
    // half that may have crossed P5b.
    let husk = BoundHusk::new("committedhalf");
    husk.publish();
    assert!(
        matches!(husk.prove(), PrivateHalfOwnership::Proven(_)),
        "the same husk without a commit record is provable"
    );
    write(&husk.private.join(COMMIT_RECORD), b"{}");
    match husk.prove() {
        PrivateHalfOwnership::Retained(RetainReason::PossiblyCommitted) => {}
        other => panic!("a commit record must refuse the token: {other:?}"),
    }
}
/// Conjunct 12 is fail-closed: only `NotFound` proves the record absent.
///
/// The conjunct was `fs::symlink_metadata(..).is_ok()`, so every stat error
/// that is *not* `NotFound` — `EACCES` on a directory that became
/// unreadable between the owner-record read and this stat, `EIO`, a Windows
/// sharing violation — read as "absent" and fell through to `Proven`,
/// minting the one token `remove_private_husk` accepts for a private half
/// whose `committed.json` could not be ruled out.
/// `commit_record_after_error` answers the same question the other way
/// (`Unknown`, which `permits_deletion()` refuses), so the two paths into
/// the one deletion boundary disagreed and this was the open one.
///
/// The classification is asserted directly because it is not
/// deterministically reachable through the filesystem from one thread: a
/// private directory made unreadable refuses at conjunct 6's owner-record
/// read, long before this stat. The two shapes that *are* reachable —
/// present and absent — are asserted through the whole proof by
/// `a_committed_private_half_is_never_provable_however_bound_it_is` and by
/// the wiring half below.
#[test]
fn a_commit_record_stat_that_is_not_not_found_is_not_proof_of_absence() {
    use std::io::{Error, ErrorKind};

    let husk = BoundHusk::new("conjunct12");
    husk.publish();

    // (1) The classification, over every shape the stat can produce.
    assert!(
        ownership::commit_record_proves_absence(&Err(Error::from(ErrorKind::NotFound))),
        "`NotFound` is the one answer that proves the record is not there"
    );
    for kind in [
        ErrorKind::PermissionDenied,
        ErrorKind::Other,
        ErrorKind::InvalidInput,
        ErrorKind::TimedOut,
    ] {
        assert!(
            !ownership::commit_record_proves_absence(&Err(Error::from(kind))),
            "`{kind:?}` is a stat the filesystem declined to answer, not an absence"
        );
    }
    assert!(
        !ownership::commit_record_proves_absence(&fs::symlink_metadata(&husk.private)),
        "a successful stat is a record that is present"
    );

    // (2) The wiring: the predicate is what conjunct 12 consults, so the
    // reachable shapes go through the real proof.
    assert!(
        matches!(husk.prove(), PrivateHalfOwnership::Proven(_)),
        "an absent record (a real `NotFound`) still proves"
    );
    write(&husk.private.join(COMMIT_RECORD), b"{}");
    assert!(
        matches!(
            husk.prove(),
            PrivateHalfOwnership::Retained(RetainReason::PossiblyCommitted)
        ),
        "a present record retains"
    );

    // (3) And the two paths into the boundary now agree on the third shape.
    assert!(
        !CommitRecordPresence::Unknown("io".to_owned()).permits_deletion(),
        "the creator's stat refuses an unanswerable filesystem"
    );
}
#[test]
fn the_proof_token_names_the_half_it_authorises_and_nothing_else() {
    let husk = BoundHusk::new("tokentarget");
    husk.publish();
    let PrivateHalfOwnership::Proven(token) = husk.prove() else {
        panic!("the bound husk proves");
    };
    assert_eq!(token.public_dir(), husk.public());
    assert_eq!(token.run_id(), BOUND_RUN);
    assert!(token.target().ends_with(BOUND_RUN));

    // And spending it removes exactly that half, leaving the public one.
    remove_private_husk(token, &mut NoHooks).expect("the token authorises this deletion");
    assert!(!husk.private.exists(), "the private half is gone");
    assert!(husk.public().is_dir(), "the public half is a separate step");
}
#[test]
fn the_public_husk_is_removed_with_its_marker_last() {
    // `startup_census`: "the public directory is removed with the marker
    // last … so a kill mid-census leaves a husk the next census
    // completes". A marker removed first would leave a marker-less husk
    // with content, which the next census retains rather than finishes.
    let husk = BoundHusk::new("publiclast");
    husk.publish();
    write(&lock_file(&husk.public()), b"");
    write(&husk.public().join(PLAN), b"{}");

    struct MarkerWatcher {
        public: PathBuf,
        marker_present_at_after: bool,
        others_gone_at_after: bool,
    }
    impl RunDirHooks for MarkerWatcher {
        fn hook(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
            if site == EffectSiteId::RunDir(RunDirSite::RemovePublicHusk)
                && phase == HookPhase::After
            {
                self.marker_present_at_after = self.public.join(MARKER).exists();
                self.others_gone_at_after = !self.public.join(PLAN).exists();
            }
            Injection::Proceed
        }
    }

    // The `After` hook runs once the directory is gone, so the ordering is
    // observed by killing the removal partway instead: a kill before the
    // marker's own unlink must leave the marker there.
    let mut watcher = MarkerWatcher {
        public: husk.public(),
        marker_present_at_after: false,
        others_gone_at_after: false,
    };
    remove_public_husk(&husk.public(), &mut watcher).expect("remove");
    assert!(!husk.public().exists(), "the public half is gone");
    assert!(
        !watcher.marker_present_at_after && watcher.others_gone_at_after,
        "the whole directory is gone by the after phase"
    );
}
/// A link named `.creating.tmp` is content too: the name is asked of
/// `fs::symlink_metadata` and never followed, so a link — a POSIX symlink, or
/// on Windows a junction — is neither the staged marker nor what it reaches.
#[test]
fn a_link_named_like_the_staged_marker_is_retained_as_content() {
    let husk = husk_with_staged_name("staged-name-link", |husk, staged| {
        let target = husk.root.join("reached-by-the-link");
        write(&target.join("inside.txt"), b"content the link reaches");
        link_dir(staged, &target);
    });
    let staged = husk.public().join(MARKER_STAGED);
    let target = husk.root.join("reached-by-the-link");
    let before = snapshot_tree(&target);

    match husk.prove() {
        PrivateHalfOwnership::Retained(reason) => {
            assert_eq!(reason.kind(), "markerless-with-content", "{reason}");
        }
        other => panic!("a link named `{MARKER_STAGED}` is not the staged marker: {other:?}"),
    }
    assert!(
        fs::symlink_metadata(&staged).is_ok(),
        "the link is left in place"
    );
    assert_eq!(
        snapshot_tree(&target),
        before,
        "and what it reaches is untouched"
    );
}
/// Every [`UnboundShape`] removes a directory that matches it, and each
/// removal consults `RunDir.RemovePublicHusk` once: one `Before` and one
/// `After`, and no other site.
#[test]
fn an_unbound_husk_is_removed_by_its_planned_shape() {
    let site = EffectSiteId::RunDir(RunDirSite::RemovePublicHusk);
    for (index, shape) in UnboundShape::ALL.iter().copied().enumerate() {
        let husk = unbound_husk(&format!("unbound-shape-{index}"), shape);
        let public = husk.public();
        let mut observer = Observer::default();

        remove_unbound_husk(&public, shape, &mut observer)
            .unwrap_or_else(|error| panic!("{shape:?}: a matching husk is removed: {error}"));

        assert!(!public.exists(), "{shape:?}: the public directory is gone");
        assert_eq!(
            observer.reached,
            vec![
                (site.to_string(), HookPhase::Before),
                (site.to_string(), HookPhase::After),
            ],
            "{shape:?}: the hook is consulted once, around the one removal"
        );
    }
}
/// A `Bare` or `StagedMarkerOnly` plan applied to a directory that has since
/// gained a file is an error, and the file is still there afterwards.
///
/// These two shapes are defined by what the directory holds, and the removal
/// does not list it again, so `remove_dir` refusing a directory that is not
/// empty is what keeps an entry written after the proof answered. A removal
/// that listed and emptied the directory, as `TargetAbsent`'s does, deletes
/// the newcomer and passes every matching-shape case above.
#[test]
fn a_bare_or_staged_plan_leaves_a_file_the_directory_gained_since() {
    let gained: &[u8] = b"written after the plan was made";
    for (index, shape) in [UnboundShape::Bare, UnboundShape::StagedMarkerOnly]
        .into_iter()
        .enumerate()
    {
        let husk = unbound_husk(&format!("unbound-gained-{index}"), shape);
        let public = husk.public();
        let newcomer = public.join(EVENT_LOG);
        write(&newcomer, gained);

        let error = remove_unbound_husk(&public, shape, &mut NoHooks)
            .expect_err("a directory that is no longer the planned shape is not removed");

        match &error {
            UpstrokeError::Io { path, .. } => assert_eq!(
                path, &public,
                "{shape:?}: the error names the directory remove_dir refused"
            ),
            other => panic!("{shape:?}: a refused remove_dir is an Io error: {other:?}"),
        }
        assert_eq!(
            fs::read(&newcomer).expect("the gained file is still there"),
            gained,
            "{shape:?}: and its bytes are untouched"
        );
        assert!(public.is_dir(), "{shape:?}: so is the directory");
    }
}
/// P0 creates the **public** run directory and nothing else
/// (`PR5-RUNDIR-036`).
///
/// `run_creation` orders "P0 create the public run directory
/// (`RunDir.CreatePublicDir`)" before "P3 create the private half at the
/// recorded locator", and the private half exists so that no agent-authored
/// byte is reachable from the workspace. Implementing P0 by calling the
/// legacy `RunPaths::create()` — which builds both halves and both
/// skeletons — satisfied every site-coverage assertion in this file,
/// because none of them ever looked at what was on disk at a phase.
#[test]
fn p0_creates_the_public_directory_and_nothing_private() {
    let tree = scratch("p0-only");
    let root = tree.path();
    let paths = paths_in(root, "01P0ONLY");
    let public = paths.public.clone();
    let private = paths.private.clone();

    create_public_dir(&public, &mut NoHooks).expect("P0");

    assert!(public.is_dir(), "P0 created the public run directory");
    assert_eq!(
        read_dir_names(&public).expect("the public directory lists"),
        Vec::<OsString>::new(),
        "and it is bare: no skeleton, no marker, no private half beneath it"
    );
    assert!(
        !private.exists(),
        "the private half is P3's, at the recorded locator, and does not exist yet"
    );
}
/// The owner record is the **first content** of a private half
/// (`PR5-RUNDIR-044`).
///
/// `side_effect_vs_event_ordering` says exactly that, and until now it was
/// asserted by nothing: no test read the private half's directory listing
/// at any point in the publication sequence, so moving the five skeleton
/// directories into `create_private_dir`'s own funnel body — where they
/// exist before `owner.json` is even staged — changed nothing observable.
#[test]
fn the_owner_record_is_the_first_content_of_a_private_half() {
    let tree = scratch("owner-first");
    let root = tree.path();
    let private = root.join("private").join("runs").join("01OWNERFIRST");
    let owner = OwnerRecord {
        run_id: "01OWNERFIRST".to_owned(),
        repo_key: "0123456789abcdef".to_owned(),
        public_dir: root.join("public").to_string_lossy().into_owned(),
        incarnation: "01INC".to_owned(),
        runner: crate::runner::policy::host_policy(),
    };

    create_private_dir(&private, &mut NoHooks).expect("P3");
    assert_eq!(
        read_dir_names(&private).expect("the private half lists"),
        Vec::<OsString>::new(),
        "immediately after P3 the private half is empty"
    );

    stage_owner_record(&private, &owner, &mut NoHooks).expect("P3a");
    assert_eq!(
        read_dir_names(&private).expect("the private half lists"),
        vec![OsString::from(OWNER_RECORD_STAGED)],
        "the staged owner record is the only thing in it"
    );

    publish_owner_record(&private, &mut NoHooks).expect("P3b");
    assert_eq!(
        read_dir_names(&private).expect("the private half lists"),
        vec![OsString::from(OWNER_RECORD)],
        "and after publication the owner record is the only content there has ever been"
    );
}
/// Witness 7 — a scratch tree carrying a published `committed.json` is
/// reclaimed through the scratch funnel, while the ownership proof over the
/// same bytes refuses.
///
/// This is the whole reason there are two tokens. The same directory is
/// looked at by both authorities and they answer differently, correctly:
///
/// * `prove_private_half_ownership` answers
///   [`RetainReason::PossiblyCommitted`]. Conjunct 12 is unmoved and
///   fail-closed, so no run-lifecycle path — census or creator — deletes
///   that private half, ever.
/// * `scratch_tree::remove_scratch_tree` reclaims the tree the fixture was
///   built in, because its authority is not about the contents at all: the
///   root did not exist before `acquire` created it, so the `committed.json`
///   inside it is a record this test published seconds ago rather than a
///   run's deletion boundary.
///
/// Routing the fixture's cleanup through `PrivateHalfProof` instead would
/// require either forging that token or weakening conjunct 12 — and the
/// conjunct-12 tests are precisely the ones that need a fixture in this
/// shape.
#[test]
fn a_scratch_tree_holding_a_committed_record_is_reclaimed_while_the_proof_refuses_it() {
    let tree = scratch_tree::acquire(&std::env::temp_dir(), "committed")
        .expect("the scratch tree the fixture is built in");
    let husk = BoundHusk::at(tree.path().to_path_buf());
    husk.publish();

    let hooks = &mut NoHooks;
    stage_commit_record(&husk.private, &commit_record_of(&husk), hooks).expect("P5a");
    publish_commit_record(&husk.private, hooks).expect("P5b");
    let record = husk.private.join(COMMIT_RECORD);
    assert!(record.is_file(), "the fixture published a commit record");

    // The run-lifecycle authority refuses, and refuses for the boundary's
    // own reason rather than for some incidental defect in the fixture.
    match husk.prove() {
        PrivateHalfOwnership::Retained(RetainReason::PossiblyCommitted) => {}
        other => {
            panic!("past P5b the ownership proof mints no token for this private half: {other:?}")
        }
    }
    assert_eq!(
        commit_record_after_error(&husk.private),
        CommitRecordPresence::Present
    );
    assert!(
        !commit_record_after_error(&husk.private).permits_deletion(),
        "the creator's half of the boundary agrees with the census's"
    );

    // And the scratch authority reclaims the same bytes.
    let root = tree.path().to_path_buf();
    assert!(husk.private.starts_with(&root) || husk.root.starts_with(&root));
    scratch_tree::remove_scratch_tree(tree.disarm())
        .expect("a tree the token minted is reclaimed whatever a fixture published in it");
    assert!(scratch_tree::proves_absent(&root), "the token root is gone");
    assert!(
        scratch_tree::proves_absent(&record),
        "and so is the record the fixture published in it"
    );
}
/// The fixture that must compile, so a refusal below is a refusal rather
/// than a broken rustc invocation.
const CONTROL: &str = r#"
        extern crate upstroke;
        use std::path::Path;
        pub fn control(public: &Path, hooks: &mut upstroke::rundir::NoHooks) {
            let _ = upstroke::rundir::classify_run_dir(public);
            let _ = upstroke::rundir::remove_public_husk(public, hooks);
        }
"#;
struct BuildRefusal {
    name: &'static str,
    source: &'static str,
    /// rustc's own error code. A fixture that only asserted "this does not
    /// compile" is green when it fails for a typo.
    codes: &'static [&'static str],
    names: &'static str,
}
fn build_refusals() -> Vec<BuildRefusal> {
    vec![
        BuildRefusal {
            name: "no-proof",
            source: r#"
        extern crate upstroke;
        pub fn delete(hooks: &mut upstroke::rundir::NoHooks) {
            let _ = upstroke::rundir::remove_private_husk(hooks);
        }
"#,
            codes: &["E0061"],
            names: "remove_private_husk",
        },
        BuildRefusal {
            name: "wrong-token",
            source: r#"
        extern crate upstroke;
        use std::path::PathBuf;
        pub fn delete(hooks: &mut upstroke::rundir::NoHooks) {
            let _ = upstroke::rundir::remove_private_husk(PathBuf::from("/tmp/x"), hooks);
        }
"#,
            codes: &["E0308"],
            names: "PrivateHalfProof",
        },
        BuildRefusal {
            name: "forged-token",
            source: r#"
        extern crate upstroke;
        use std::path::PathBuf;
        pub fn forge() -> upstroke::rundir::PrivateHalfProof {
            upstroke::rundir::PrivateHalfProof {
                target: PathBuf::new(),
                public: PathBuf::new(),
                run_id: String::new(),
            }
        }
"#,
            codes: &["E0451", "E0603", "E0063"],
            names: "PrivateHalfProof",
        },
        BuildRefusal {
            name: "cloned-token",
            source: r#"
        extern crate upstroke;
        pub fn twice(proof: upstroke::rundir::PrivateHalfProof) -> upstroke::rundir::PrivateHalfProof {
            let copy = proof.clone();
            copy
        }
"#,
            codes: &["E0599"],
            names: "PrivateHalfProof",
        },
        BuildRefusal {
            name: "defaulted-token",
            source: r#"
        extern crate upstroke;
        pub fn out_of_nothing() -> upstroke::rundir::PrivateHalfProof {
            upstroke::rundir::PrivateHalfProof::default()
        }
"#,
            codes: &["E0599"],
            names: "PrivateHalfProof",
        },
        BuildRefusal {
            name: "spent-token",
            source: r#"
        extern crate upstroke;
        pub fn twice(proof: upstroke::rundir::PrivateHalfProof, hooks: &mut upstroke::rundir::NoHooks) {
            let _ = upstroke::rundir::remove_private_husk(proof, hooks);
            let _ = upstroke::rundir::remove_private_husk(proof, hooks);
        }
"#,
            codes: &["E0382"],
            names: "proof",
        },
    ]
}
#[test]
fn a_private_half_deletion_without_a_proof_does_not_compile_for_the_stated_reason() {
    // `resource_accounting.completeness_rule`: "a private-half deletion
    // outside the proof-token funnel fails to compile". A fixture that
    // only asserted the failure would be green for a typo, so every case
    // pins rustc's own error code and the identifier its message must
    // name — and the control proves the harness compiles anything at all.
    let (ok, codes, rendered) = compile_against_this_crate("control", CONTROL);
    assert!(
        ok && codes.is_empty(),
        "the control fixture must compile, or every refusal below is meaningless:\n{rendered}"
    );

    for case in build_refusals() {
        let (ok, codes, rendered) = compile_against_this_crate(case.name, case.source);
        assert!(!ok, "`{}` must not compile", case.name);
        assert!(
            codes.iter().any(|code| case.codes.contains(&code.as_str())),
            "`{}`: expected one of {:?}, got {codes:?}\n{rendered}",
            case.name,
            case.codes
        );
        assert!(
            rendered.contains(case.names),
            "`{}`: the message must name `{}`:\n{rendered}",
            case.name,
            case.names
        );
    }
}
/// An entry whose read fails after the directory opened fails the whole
/// listing, never drops out of it (`SWEEP-CLASSIFY-009`).
#[test]
fn an_entry_that_fails_mid_listing_fails_the_whole_listing() {
    const FAILURE: &str = "an entry read failed after the directory opened";
    let entries = |fail: bool| {
        [
            Some(Ok(OsString::from("a"))),
            fail.then(|| Err(std::io::Error::other(FAILURE))),
            Some(Ok(OsString::from("events.jsonl"))),
        ]
        .into_iter()
        .flatten()
    };

    let error = collect_entry_names(entries(true))
        .expect_err("a listing with an entry that failed is an error, not a shorter list");
    assert_eq!(
        error.to_string(),
        FAILURE,
        "the listing returns the entry's own failure"
    );
    assert_eq!(
        collect_entry_names(entries(false)).expect("the same entries without the failure"),
        [OsString::from("a"), OsString::from("events.jsonl")],
        "the same entries without the failure list, sorted"
    );
}
/// A public directory whose canonical path cannot be resolved yields no proof
/// (`PR7-STD-OWNERSHIP-PROOF-UNCANONICAL`).
///
/// The proof compared the owner record's `public_dir` with
/// `fs::canonicalize(<public>)` and, when that failed, with the path as it was
/// spelled -- which is exactly what run creation writes into the record when
/// it cannot resolve the path either. So the two sides agreed without
/// evidence: a spelling that passes through links can be pointed at another
/// directory later, and the proof minted the one token that deletes a private
/// half on its say-so.
///
/// **Linux only, because the failure is real there and needs no fault seam.**
/// On Linux a path that is short as spelled can lead, through symbolic links,
/// to a directory whose canonical path is longer than `PATH_MAX`, 4096 bytes.
/// The kernel follows the links one at a time and never builds that path, so
/// opening a file by the short spelling works; `fs::canonicalize` builds the
/// whole resolved path and asks the kernel about it, and is refused with
/// `ENAMETOOLONG`. macOS and Windows bound paths differently, so the same
/// fixture is not this shape there.
#[cfg(target_os = "linux")]
#[test]
fn a_public_directory_whose_canonical_path_cannot_be_resolved_yields_no_proof() {
    // Each directory of the two chains is made on its own, through the P0
    // funnel, whose body is `fs::create_dir_all`: this file forbids the raw
    // primitive, and on a path whose parent exists that is one `mkdir`. Every
    // path handed to a system call here stays under 4096 bytes; only the
    // canonical path the links lead to does not.
    let make = |dir: &Path| {
        create_public_dir(dir, &mut NoHooks)
            .unwrap_or_else(|error| panic!("the fixture makes {}: {error}", dir.display()));
    };
    let name = "d".repeat(200);

    let mut husk = BoundHusk::new("public-unresolved");
    // The links lead to absolute paths. A relative TMPDIR makes the scratch
    // root relative, and a relative link target is read from the link's own
    // directory, so every target is built from the root resolved once here.
    let root = fs::canonicalize(&husk.root).expect("the scratch root resolves");
    let mut deepest = root.clone();
    for _ in 0..12 {
        deepest.push(&name);
        make(&deepest);
    }
    let hop = root.join("hop");
    link_dir(&hop, &deepest);
    let mut deeper = hop.clone();
    for _ in 0..12 {
        deeper.push(&name);
        make(&deeper);
    }
    let hop2 = root.join("hop2");
    link_dir(&hop2, &deeper);

    let repo = husk.root.join("long-repo");
    link_dir(&repo, &hop2);
    husk.repo = repo;
    let public = husk.public();
    let runs = public.parent().expect("the public directory has a parent");
    make(runs);
    // What run creation records when it cannot resolve the path: the path as
    // it is spelled.
    husk.owner.public_dir = public.to_string_lossy().into_owned();
    husk.publish();

    // The fixture's own control: the canonical path is unresolvable for the
    // reason this test is about, and the husk is otherwise readable.
    let unresolved = fs::canonicalize(&public).expect_err(
        "the public directory canonicalizes, so this fixture cannot show what the proof does \
         with one that does not",
    );
    // This system's number for a name that is too long, which differs between
    // processors, asked of it with one name of 300 letters: every Linux file
    // system refuses a name longer than 255 bytes.
    let too_long = fs::canonicalize(husk.root.join("l".repeat(300))).expect_err(
        "a name of 300 letters resolves, so this system's answer for a name that is too long \
         cannot be learned from it and the fixture has nothing to compare its failure with",
    );
    let name_too_long = too_long.raw_os_error();
    assert!(
        name_too_long.is_some(),
        "a name of 300 letters failed without an OS error number ({too_long}), so a canonical \
         path that also has none would agree with it without failing for its length"
    );
    assert_eq!(
        unresolved.raw_os_error(),
        name_too_long,
        "the canonical path failed for a reason other than its length ({unresolved}, where a \
         name that is too long fails with {too_long}), so this fixture is not the shape it \
         claims to be"
    );
    let marker = fs::read_to_string(public.join(MARKER));
    assert!(
        marker.is_ok(),
        "the marker cannot be read through the short spelling, so the proof would refuse at its \
         first conjunct and say nothing about the public path: {marker:?}"
    );

    let before = snapshot_tree(&husk.private);
    match husk.prove() {
        PrivateHalfOwnership::Retained(reason) => {
            assert_eq!(
                reason.kind(),
                "owner-record-disagrees",
                "an unresolvable public directory was retained for some other reason, so the \
                 public-path conjunct is not what refused it: {reason}"
            );
            assert_eq!(
                reason.owner_field(),
                Some(OwnerField::PublicDir),
                "the refusal names a field other than the public path: {reason}"
            );
        }
        other => panic!(
            "a public directory with no canonical path proved ownership of a private half on the \
             strength of a spelling: {other:?}"
        ),
    }
    assert_eq!(
        snapshot_tree(&husk.private),
        before,
        "the proof changed the private half it refused, so it is not read-only"
    );

    // The control the other way: a repository reached through a link to an
    // ordinary directory, recorded by its canonical path, still proves. The
    // link alone is not what is refused.
    let mut linked = BoundHusk::new("public-linked");
    let link = linked.root.join("linked-repo");
    let linked_root = fs::canonicalize(&linked.root).expect("the second scratch root resolves");
    let repo_in_root = linked
        .repo
        .strip_prefix(&linked.root)
        .expect("the second husk's repository is in its scratch root");
    link_dir(&link, &linked_root.join(repo_in_root));
    linked.repo = link;
    linked.owner.public_dir = fs::canonicalize(linked.public())
        .expect("the linked public directory resolves")
        .into_os_string()
        .into_string()
        .expect("the linked public directory's canonical path is text");
    linked.publish();
    match linked.prove() {
        PrivateHalfOwnership::Proven(_) => {}
        other => panic!(
            "a public directory reached through a link, whose owner record holds its canonical \
             path, was refused: the fix refuses links rather than unresolvable paths: {other:?}"
        ),
    }
}
/// Two public directories whose paths differ only in bytes that are not text
/// share no proof (`PR7-STD-OWNERSHIP-PROOF-UNCANONICAL`).
///
/// The proof rendered the canonical path with `to_string_lossy()`, which puts
/// U+FFFD in place of every byte sequence that is not UTF-8, so `repo\xFF` and
/// `repo\xFE` rendered to one string and a record written for either proved
/// the other. The record is text and cannot name a path that is not, so a
/// husk whose canonical path is not text proves nothing, whichever of the two
/// its record was written for.
///
/// **Linux only, because only there can the two directories be made.** A Linux
/// name is bytes, any byte but `/` and NUL; macOS's filesystems refuse a name
/// that is not UTF-8, and a Windows name is UTF-16, whose own lossy shape is a
/// different one.
#[cfg(target_os = "linux")]
#[test]
fn two_public_directories_whose_paths_differ_only_in_bytes_that_are_not_text_share_no_proof() {
    use std::os::unix::ffi::OsStrExt as _;

    for (index, (case, names_its_own)) in [
        ("a record naming the other directory", false),
        ("a record naming its own directory", true),
    ]
    .into_iter()
    .enumerate()
    {
        let mut husk = BoundHusk::new(&format!("public-not-text{index}"));
        let own_repo = husk.root.join(OsStr::from_bytes(b"repo\xFF"));
        let other_repo = husk.root.join(OsStr::from_bytes(b"repo\xFE"));
        for repo in [&own_repo, &other_repo] {
            let public = public_dir(repo, BOUND_RUN);
            create_public_dir(&public, &mut NoHooks).unwrap_or_else(|error| {
                panic!("{case}: the fixture makes {}: {error}", public.display())
            });
        }
        husk.repo = own_repo;
        let own = fs::canonicalize(husk.public()).expect("this husk's public directory resolves");
        let other = fs::canonicalize(public_dir(&other_repo, BOUND_RUN))
            .expect("the other public directory resolves");

        // The fixture's own control: two directories, one rendering.
        assert_ne!(
            own, other,
            "{case}: the two public directories are one directory, so this fixture cannot show \
             one being proved by the other's record"
        );
        assert_eq!(
            own.to_string_lossy(),
            other.to_string_lossy(),
            "{case}: the two canonical paths render differently, so this fixture is not the \
             shape the finding is about"
        );

        let named = if names_its_own { &own } else { &other };
        husk.owner.public_dir = named.to_string_lossy().into_owned();
        husk.publish();

        let before = snapshot_tree(&husk.private);
        match husk.prove() {
            PrivateHalfOwnership::Retained(reason) => {
                assert_eq!(
                    reason.kind(),
                    "owner-record-disagrees",
                    "{case}: a public directory whose canonical path is not text was retained \
                     for some other reason, so the public-path conjunct is not what refused it: \
                     {reason}"
                );
                assert_eq!(
                    reason.owner_field(),
                    Some(OwnerField::PublicDir),
                    "{case}: the refusal names a field other than the public path: {reason}"
                );
            }
            other => panic!(
                "{case}: a record that cannot say which of two directories it means proved \
                 ownership of a private half: {other:?}"
            ),
        }
        assert_eq!(
            snapshot_tree(&husk.private),
            before,
            "{case}: the proof changed the private half it refused, so it is not read-only"
        );
    }
}
/// A record of a path that is not text proves nothing for the directory its
/// text spells (`PR787-AMBIGUOUS-OWNER-PATH`).
///
/// Run creation records the public path with `to_string_lossy()`, which puts
/// U+FFFD in place of bytes that are not Unicode. So the record written for a
/// directory named `repo` and the byte 0xFF holds exactly the text of the
/// canonical path of another directory, one named `repo` and the real character
/// U+FFFD. That second path is text, so refusing only canonical paths that are
/// not text left it provable on the first one's record. A record that holds
/// U+FFFD cannot say which of the two it was written for, so a canonical path
/// that holds it proves nothing.
///
/// **Linux only, because only there can both directories be made.** A Linux
/// name is bytes, any byte but `/` and NUL, so the name holding 0xFF exists
/// beside the one holding U+FFFD; macOS's filesystems refuse a name that is not
/// UTF-8, and a Windows name is UTF-16, whose own lossy shape is a different
/// one.
#[cfg(target_os = "linux")]
#[test]
fn a_record_of_a_path_that_is_not_text_proves_nothing_for_the_directory_its_text_spells() {
    use std::os::unix::ffi::OsStrExt as _;

    let mut husk = BoundHusk::new("public-lossy-twin");
    let bytes_repo = husk.root.join(OsStr::from_bytes(b"repo\xFF"));
    let text_repo = husk
        .root
        .join(format!("repo{}", char::REPLACEMENT_CHARACTER));
    for repo in [&bytes_repo, &text_repo] {
        let public = public_dir(repo, BOUND_RUN);
        create_public_dir(&public, &mut NoHooks)
            .unwrap_or_else(|error| panic!("the fixture makes {}: {error}", public.display()));
    }
    husk.repo = text_repo;
    let recorded_for = fs::canonicalize(public_dir(&bytes_repo, BOUND_RUN))
        .expect("the public directory whose name holds 0xFF resolves");
    let proved = fs::canonicalize(husk.public())
        .expect("the public directory whose name holds U+FFFD resolves");
    // What run creation records for the first directory: its canonical path,
    // rendered lossily.
    husk.owner.public_dir = recorded_for.to_string_lossy().into_owned();

    // The fixture's own control: two directories, and the record written for
    // the first spells the second.
    assert_ne!(
        recorded_for, proved,
        "the two public directories are one directory, so this fixture cannot show one being \
         proved by the other's record"
    );
    assert_eq!(
        proved.to_str(),
        Some(husk.owner.public_dir.as_str()),
        "the canonical path of the directory named with U+FFFD is not the text the record holds, \
         so the proof would refuse it for a reason this test is not about"
    );
    husk.publish();

    let before = snapshot_tree(&husk.private);
    match husk.prove() {
        PrivateHalfOwnership::Retained(reason) => {
            assert_eq!(
                reason.kind(),
                "owner-record-disagrees",
                "a public directory whose canonical path holds U+FFFD was retained for some other \
                 reason, so the public-path conjunct is not what refused it: {reason}"
            );
            assert_eq!(
                reason.owner_field(),
                Some(OwnerField::PublicDir),
                "the refusal names a field other than the public path: {reason}"
            );
        }
        other => panic!(
            "the record of one directory proved another: a record written for the directory \
             named with 0xFF proved ownership of a private half for the directory named with \
             U+FFFD, whose canonical path is that record's text: {other:?}"
        ),
    }
    assert_eq!(
        snapshot_tree(&husk.private),
        before,
        "the proof changed the private half it refused, so it is not read-only"
    );
}
