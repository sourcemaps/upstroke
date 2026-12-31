#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn assert_object_row_coverage(mut checked: Vec<ObjectSite>) {
    // And the domain is the enum's, not the author's memory.
    checked.sort();
    checked.dedup();
    assert_eq!(
        checked.len(),
        ObjectSite::ALL.len(),
        "every Object site the frozen enum declares has a row observation; missing: {:?}",
        ObjectSite::ALL
            .iter()
            .filter(|site| !checked.contains(site))
            .collect::<Vec<_>>()
    );
}

pub(super) fn assert_id_unread_residue(repository: &Path, tree: &str) {
    // The child died at `IdUnread`: the object is in the store and no id
    // was ever recorded anywhere.
    let unreachable = unreachable_objects(repository).expect("fsck");
    assert!(
        !unreachable.is_empty(),
        "the object the child wrote survives its death"
    );
    assert_eq!(
        classify_object_residue(
            EffectSiteId::Object(ObjectSite::CandidateCommitTree),
            &ResidueTarget::new(repository)
        )
        .expect("classify"),
        ObjectResidue::Internal,
        "and the durable state classifies as the internal residue class"
    );
    assert!(!tree.is_empty());
}

pub(super) fn assert_synthetic_recovery(
    records: &[(EffectSiteId, SyntheticRecord)],
    quiescence_broken: usize,
    object_store_only: usize,
) {
    // Distinct-value counts rather than prose: the grid is 24 (site,
    // element) pairs, and the two halves of the Verify boundary are 12 and
    // 12. A site that grows an element, or an element that changes side,
    // moves one of these.
    assert_eq!(
        records.len(),
        residue_classified_sites()
            .iter()
            .map(|site| site.residue_elements().len())
            .sum::<usize>(),
        "one record per (site, element) the frozen enums register"
    );
    assert_eq!(records.len(), 24, "the frozen grid is 24 pairs");
    assert_eq!(
        quiescence_broken, 12,
        "elements that make a worktree non-quiescent"
    );
    assert_eq!(object_store_only, 12, "elements that are R27 and Git's");
    assert!(
        records
            .iter()
            .all(|(_, record)| record.classified == ObjectResidue::Internal),
        "every element of every registered class classifies into that class"
    );

    // The evidence record, in the packet's own type, per site.
    for site in residue_classified_sites() {
        let synthetic: Vec<SyntheticRecord> = records
            .iter()
            .filter(|(seen, _)| *seen == site)
            .map(|(_, record)| *record)
            .collect();
        assert_eq!(synthetic.len(), site.residue_elements().len());
        let evidence = Evidence::RecoveryProven {
            synthetic,
            sampling: SamplingRecord {
                n: SAMPLING_N,
                histogram: ClassHistogram::default(),
                unclassified: 0,
                recovered: true,
            },
        };
        assert_eq!(
            evidence.label(),
            EvidenceLabel::RecoveryProven,
            "a residue class never carries an executed-hook claim"
        );
        assert!(!evidence.claims_execution());
    }
}

/// `slice_contract.proof_tests[7]`: "IdUnread hook tests for the
/// commit-tree primitives".
#[test]
fn the_commit_tree_primitives_consult_their_id_unread_point() {
    let fixture = Fixture::created("id-unread");
    let (mut hooks, shared) = harness();
    let tree = git(
        &fixture.base,
        &["rev-parse", &format!("{}^{{tree}}", fixture.head)],
    );
    fixture
        .manager
        .snapshot_commit_tree(&mut hooks, &tree, &fixture.head)
        .expect("ephemeral");
    fixture
        .manager
        .candidate_commit_tree(&mut hooks, &tree, &fixture.head, "candidate")
        .expect("candidate");

    let harness = shared.lock().expect("harness");
    let mut with_point = Vec::new();
    for site in lane_sites() {
        let declared = site.sub_effects().contains(&SubEffectPoint::IdUnread);
        let reached = harness.reached_point(site, SubEffectPoint::IdUnread, InjectionMode::Kill);
        assert_eq!(
            declared, reached,
            "`{site}` declares IdUnread = {declared} but the funnels reached it = {reached}"
        );
        if declared {
            with_point.push(site);
        }
    }
    assert_eq!(
        with_point.len(),
        2,
        "exactly the two commit-tree sites expose IdUnread: {with_point:?}"
    );
    assert!(
        !harness.observed(
            EffectSiteId::Object(ObjectSite::CandidateCommitTree),
            HookPhase::Point {
                point: SubEffectPoint::IdUnread,
                mode: InjectionMode::Kill,
            }
        ),
        "reaching a point is not executing its injection: nothing was armed"
    );
}

/// The durable state a kill at `IdUnread` leaves, without aborting this
/// process: the object is written and no id was recorded.
///
/// `transaction_fault_matrix[T-CAND-OBJ].resume_action` for that prefix is
/// "(a) nothing to delete: the unpinned object is left to Git (never
/// adopted)". The abort itself is exercised by
/// `a_kill_at_id_unread_aborts_before_the_id_is_recorded`, which runs in a
/// child process because `Injection::Kill` aborts by design.
#[test]
fn a_kill_at_id_unread_leaves_a_gc_owned_object_nothing_adopts() {
    let fixture = Fixture::created("id-unread-residue");
    let tree = git(
        &fixture.base,
        &["rev-parse", &format!("{}^{{tree}}", fixture.head)],
    );
    let commit = fixture
        .manager
        .candidate_commit_tree(&mut NoHooks, &tree, &fixture.head, "candidate")
        .expect("candidate commit");

    // The parent never recorded the id: exactly `IdUnread`.
    let target = ResidueTarget::new(&fixture.base);
    assert_eq!(
        classify_object_residue(
            EffectSiteId::Object(ObjectSite::CandidateCommitTree),
            &target
        )
        .expect("classify"),
        ObjectResidue::Internal
    );
    // And with the id recorded, the very same durable state is the after
    // phase. The classifier's answer is a function of the record, which is
    // what `IdUnread` is defined by the absence of.
    assert_eq!(
        classify_object_residue(
            EffectSiteId::Object(ObjectSite::CandidateCommitTree),
            &ResidueTarget::new(&fixture.base).published(&commit)
        )
        .expect("classify"),
        ObjectResidue::After
    );

    let before = unreachable_objects(&fixture.base).expect("fsck");
    assert!(before.contains(&commit));
    fixture
        .manager
        .reclaim_intents(&mut NoHooks)
        .expect("the tabled recovery");
    let after = unreachable_objects(&fixture.base).expect("fsck");
    assert!(
        after.contains(&commit),
        "fsck still lists the object unreachable and untouched: the run never deletes it"
    );
}

#[test]
fn classify_object_residue_refuses_a_site_that_registers_no_class() {
    let fixture = Fixture::created("classifier-domain");
    let target = ResidueTarget::new(&fixture.base);
    for site in lane_sites() {
        let answer = classify_object_residue(site, &target);
        assert_eq!(
            answer.is_ok(),
            !site.residue_classes().is_empty(),
            "`{site}` registers {} residue classes, so the classifier must {} it",
            site.residue_classes().len(),
            if site.residue_classes().is_empty() {
                "refuse"
            } else {
                "answer for"
            }
        );
    }
    let message = refusal_of(
        &classify_object_residue(EffectSiteId::Worktree(WorktreeSite::Verify), &target)
            .expect_err("a site with no class refuses"),
    );
    assert!(
        message.contains("registers no residue class"),
        "the refusal must name its reason: {message}"
    );
}

/// `command_internal_sub_effects`: "the classifier is **total** over
/// `{None, Internal, After}` for every Object site and for `Worktree.Add` /
/// `Snapshot.Add`".
///
/// Totality is proved by *producing all three at every site*, not by an
/// exhaustive `match` returning a default. The site list is
/// [`residue_classified_sites`], derived from the frozen enums — a grid over
/// the sites its author remembered is the `bounded_grid` failure this
/// project has recorded three times.
#[test]
fn the_classifier_is_total_over_three_classes_for_every_registered_site() {
    let sites = residue_classified_sites();
    assert_eq!(
        sites.len(),
        ObjectSite::ALL.len() + 3,
        "six Object sites plus Worktree.Add, Worktree.AddStaging and Snapshot.Add: {sites:?}"
    );
    for site in &sites {
        let observed = observed_three_classes(*site);
        assert_eq!(
            observed,
            [
                ObjectResidue::None,
                ObjectResidue::Internal,
                ObjectResidue::After
            ],
            "`{site}` must answer each of the three classes for the state that is that class"
        );
    }
    // And every value of the codomain was produced, which is the property
    // a per-site assertion alone would not state.
    assert_eq!(ObjectResidue::ALL.len(), 3);
}

/// Git 2.43 opens none of these: it refuses a `gitdir:` line that names no
/// path as an "invalid gitfile format" and each of the others as "not a git
/// repository". The adds read any text after `gitdir:` as a git dir, so all of
/// them classified as the after phase
/// (`PR128-REVIEW-ADD-STATE-DOES-NOT-ESTABLISH-A-GIT-DIRECTORY`).
#[test]
fn a_git_pointer_with_no_git_dir_behind_it_is_an_unpopulated_worktree() {
    let fixture = Fixture::created("residue-no-git-dir");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let path = fixture.manager.slot_path(&slot);
    let site = EffectSiteId::Worktree(WorktreeSite::Add);
    let target = ResidueTarget::new(&fixture.base).at(&path);
    let admin = git_dir_of(&path)
        .expect("git dir")
        .expect("linked worktree");
    let pointer = path.join(".git");
    let original = fs::read(&pointer).expect("the pointer");
    let assert_unpopulated = |state: &str| {
        assert_eq!(
            head_commit(&fixture.base, &path).expect("git runs"),
            None,
            "the control: Git opens no git dir for {state:?}"
        );
        assert_eq!(
            classify(site, &target),
            ObjectResidue::Internal,
            "no git dir is behind {state:?}"
        );
        assert_eq!(
            observed_residue_elements(site, &target).expect("observe"),
            vec![ResidueElement::RegisteredUnpopulatedWorktree],
            "no git dir is behind {state:?}"
        );
    };

    // A checkout may hold a file named `HEAD`, which a pointer that names no
    // path must not find.
    write_file(&path.join("HEAD"), b"a file of the user's\n");
    let plain = fixture.root.join("plain");
    create_dir(&plain);
    let file = fixture.root.join("file");
    write_file(&file, b"not a directory\n");
    for content in [
        "gitdir:\n".to_owned(),
        format!(
            "gitdir: {}\n",
            as_git_writes_it(&fixture.root.join("absent"))
        ),
        format!("gitdir: {}\n", as_git_writes_it(&plain)),
        format!("gitdir: {}\n", as_git_writes_it(&file)),
    ] {
        write_file(&pointer, content.as_bytes());
        assert_unpopulated(&content);
    }

    write_file(&pointer, &original);
    assert_eq!(
        classify(site, &target),
        ObjectResidue::After,
        "the control: the pointer the add wrote"
    );
    write_file(&admin.join("HEAD"), b"");
    assert_unpopulated("a git dir whose HEAD is empty");
}

/// Git opens a git dir through a link, and through a relative pointer, which
/// it reads against the checkout that holds it. Neither is residue.
#[cfg(unix)]
#[test]
fn a_git_dir_behind_a_link_or_a_relative_pointer_is_a_populated_worktree() {
    let fixture = Fixture::created("residue-git-dir-spellings");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let path = fixture.manager.slot_path(&slot);
    let site = EffectSiteId::Worktree(WorktreeSite::Add);
    let target = ResidueTarget::new(&fixture.base).at(&path);
    let admin = git_dir_of(&path)
        .expect("git dir")
        .expect("linked worktree");
    let link = path.with_file_name("admin-link");
    super::fixture::link_directory(&admin, &link);
    for content in [
        format!("gitdir: {}\n", link.display()),
        "gitdir: ../admin-link\n".to_owned(),
    ] {
        write_file(&path.join(".git"), content.as_bytes());
        assert_eq!(
            head_commit(&fixture.base, &path).expect("git runs"),
            Some(fixture.head.clone()),
            "the control: Git opens the git dir behind {content:?}"
        );
        assert_eq!(
            classify(site, &target),
            ObjectResidue::After,
            "a git dir is behind {content:?}"
        );
    }

    // The relative pointer is still in place: the names in the git dir are
    // read behind it too.
    write_file(&admin.join("index.lock"), b"");
    assert_eq!(
        classify(EffectSiteId::Object(ObjectSite::CandidateStage), &target),
        ObjectResidue::Internal,
        "the index lock behind a relative pointer"
    );
}

/// Only an actual not-found is absence (§7): a git dir this process cannot
/// search is an error naming what it could not inspect, for the adds as for
/// the object sites. Evaluated on the Unix legs, where a mode bit binds a
/// non-root user.
#[cfg(unix)]
#[test]
fn a_git_dir_the_adds_cannot_search_is_an_error_and_not_a_class() {
    let fixture = Fixture::created("residue-sealed-git-dir");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let path = fixture.manager.slot_path(&slot);
    let sealed = fixture.root.join("sealed");
    let head = sealed.join("HEAD");
    create_dir(&sealed);
    write_file(
        &path.join(".git"),
        format!("gitdir: {}\n", sealed.display()).as_bytes(),
    );
    let _restored = super::fixture::ModeRestored::of(&sealed);
    super::fixture::set_mode(&sealed, 0o000);
    assert!(
        fs::symlink_metadata(&head)
            .is_err_and(|error| error.kind() == std::io::ErrorKind::PermissionDenied),
        "prerequisite not met: the mode bit did not bind (running as root or with \
         CAP_DAC_OVERRIDE); this test needs an unprivileged user"
    );

    let error = classify_object_residue(
        EffectSiteId::Worktree(WorktreeSite::Add),
        &ResidueTarget::new(&fixture.base).at(&path),
    )
    .expect_err("the classifier does not answer for a git dir it could not search");
    assert!(
        matches!(&error, UpstrokeError::Io { path, .. } if path == &head),
        "the error names the HEAD it could not inspect: {error}"
    );
}

/// The classifier's `Io` also names a path of the shared object store: what it
/// reads there is no residue name of the worktree's git dir
/// (`PR128-REVIEW2-ERROR-CONTRACTS-FALSE`). Evaluated on the Unix legs, where
/// a mode bit binds a non-root user.
#[cfg(unix)]
#[test]
fn an_object_store_the_classifier_cannot_read_is_an_error_naming_the_store_path() {
    let fixture = Fixture::created("residue-sealed-store");
    let objects = object_directory(&fixture.base).expect("object directory");
    let _restored = super::fixture::ModeRestored::of(&objects);
    // Searchable and not listable: `git fsck` opens the store's directories by
    // name and passes, and the scan for temporary object files lists them.
    super::fixture::set_mode(&objects, 0o300);
    assert!(
        fs::read_dir(&objects)
            .is_err_and(|error| error.kind() == std::io::ErrorKind::PermissionDenied),
        "prerequisite not met: the mode bit did not bind (running as root or with \
         CAP_DAC_READ_SEARCH); this test needs an unprivileged user"
    );

    let error = classify_object_residue(
        EffectSiteId::Object(ObjectSite::CandidateCommitTree),
        &ResidueTarget::new(&fixture.base),
    )
    .expect_err("the classifier does not answer for a store it could not read");
    assert!(
        matches!(&error, UpstrokeError::Io { path, .. } if path == &objects),
        "the error names the store it could not list: {error}"
    );
}

/// [`is_mingw_real_git`] accepts the real git under each of the four MinGW
/// prefixes, and refuses Git for Windows' launchers, the MSYS2 `usr\bin\git.exe`
/// and `git` by name.
#[test]
fn sampled_git_real_git_check_accepts_mingw_prefixes_and_refuses_launchers() {
    for real in [
        r"C:\Program Files\Git\mingw64\bin\git.exe",
        r"C:\Program Files\Git\ucrt64\bin\git.exe",
        r"C:\Program Files\Git\clangarm64\bin\git.exe",
        r"C:\Program Files\Git\mingw32\bin\git.exe",
        r"C:/Program Files/Git/ucrt64\bin\git.exe",
    ] {
        assert!(is_mingw_real_git(Path::new(real)), "{real} is the real git");
    }
    for launcher in [
        r"C:\Program Files\Git\cmd\git.exe",
        r"C:\Program Files\Git\bin\git.exe",
        r"C:\Program Files\Git\usr\bin\git.exe",
        "git",
    ] {
        assert!(
            !is_mingw_real_git(Path::new(launcher)),
            "{launcher} is not the real git"
        );
    }
}

/// [`may_sample_as_git`] asked about a Windows host refuses Git for Windows'
/// launchers and `git` by name and accepts the real git; asked about any
/// other host, it accepts `git` by name. It runs on every platform, so the
/// refusal is checked on hosts that never sample on Windows.
#[test]
fn sampled_git_decision_refuses_launchers_on_a_windows_host() {
    for launcher in [
        r"C:\Program Files\Git\cmd\git.exe",
        r"C:\Program Files\Git\bin\git.exe",
        "git",
    ] {
        assert!(
            !may_sample_as_git(Path::new(launcher), true),
            "a Windows host must not sample {launcher}"
        );
    }
    let real = r"C:\Program Files\Git\ucrt64\bin\git.exe";
    assert!(
        may_sample_as_git(Path::new(real), true),
        "a Windows host samples {real}"
    );
    assert!(
        may_sample_as_git(Path::new("git"), false),
        "a host other than Windows samples git by name"
    );
}

/// The tripwire's own controls: what it does catch, and one thing it does not.
///
/// The first violation is the one the census was written for — a fixed Git
/// argument spelt `OsString::from("…")` beside the shared list. The second is
/// pass 1's: `"--ignore-errors".into()` is the same defect in another
/// spelling, and it left both `OsString::from` counts where they were, which
/// is why literals are counted at all. The negative case is the same text in a
/// comment, which is what blanking is for; the third case shows the extent is
/// taken from the blanked text, so a literal cannot end the body early.
///
/// **None of this makes the census a guarantee.** A `const`, a variable, a
/// call, or the decoy function of pass 3's finding 1 all pass every assertion
/// here. The controls prove it catches what it claims to catch, and the claim
/// is small.
#[test]
fn the_sampled_argv_census_counts_code_and_never_comments() {
    let clean = "\
impl WorkspaceManager {
    pub fn sampled(&self) {
        let mut argv = fixed(&Self::SAMPLED_ARGV);
        // Never OsString::from(\"--force\") here: it belongs in the list.
        argv.push(OsString::from(commit));
    }
}
";
    let comment = "// Never OsString::from(\"--force\") here: it belongs in the list.";
    assert_eq!(
        sampled_argv_counts(clean, "pub fn sampled("),
        SampledArgvCounts {
            from_literal: 0,
            dynamic: 1,
            literals: 0,
        },
        "a comment naming either construct is prose and is not an argument"
    );

    let inline = clean.replace(comment, "argv.push(OsString::from(\"--force\"));");
    assert_eq!(
        sampled_argv_counts(&inline, "pub fn sampled("),
        SampledArgvCounts {
            from_literal: 1,
            dynamic: 2,
            literals: 1,
        },
        "an argument spelt `OsString::from(\"…\")` must move every count that can see it"
    );

    // **The reviewer's false-boundary reproduction** (PR #136 pass 2,
    // finding 1): a raw string carrying a line of four spaces and a brace,
    // added together with a Git argument. Over unblanked text the scan stops
    // inside that raw string and reads a body short of the real one, and the
    // injected argument makes the truncated counts match what was declared.
    // The structural extent is not fooled, so the counts are the true ones.
    let truncating = clean.replace(
        comment,
        "argv.push(OsString::from(flag));\n        let _boundary = r\"\n    }\n\";",
    );
    assert_eq!(
        sampled_argv_counts(&truncating, "pub fn sampled("),
        SampledArgvCounts {
            from_literal: 0,
            dynamic: 2,
            literals: 1,
        },
        "the extent comes from the blanked text, so the whole body is read: two \
         `OsString::from(` and one literal, the raw string itself — a scan that stopped \
         inside that raw string would see the second `argv.push` and neither of the \
         literals after it"
    );

    let sibling = clean.replace(comment, "argv.push(\"--ignore-errors\".into());");
    let counts = sampled_argv_counts(&sibling, "pub fn sampled(");
    assert_eq!(
        (counts.from_literal, counts.dynamic),
        (0, 1),
        "the reviewer's reproduction: `.into()` moves neither `OsString::from` count, which \
         is exactly why this census was fail-open"
    );
    assert_eq!(
        counts.literals, 1,
        "…and it is the literal count that sees it, which is the repair"
    );
}

/// A rung inside [`RUNG_SPIN_WITHIN`], from a clock at zero, is spun out
/// and never slept: a sleep there would have no margin left to take up its
/// overshoot, and the test's overshoot, [`RUNG_TEST_OVERSHOOT`], is as late
/// as the macOS job's latest kill fired.
#[test]
fn a_rung_inside_the_spin_margin_is_never_slept() {
    // A number, not a fraction of `RUNG_SPIN_WITHIN`: a rung taken from the
    // margin would shrink with it, and a margin of zero would leave this
    // test nothing to wait.
    let rung = std::time::Duration::from_millis(200);
    let wait = wait_out_rung_on_a_fake_clock(rung, std::time::Duration::ZERO, RUNG_TEST_OVERSHOOT);
    assert!(
        wait.sleeps.is_empty(),
        "a rung of {rung:?} from a clock at zero is inside the {RUNG_SPIN_WITHIN:?} margin, \
         and the wait asked for the sleeps {:?}",
        wait.sleeps
    );
    wait.assert_returned_at_first_reading_past(rung);
}

/// A sleep that returns 148.311690 ms late, inside the margin, does not
/// make the kill late: the wait sleeps only to the margin short of the
/// rung, the overshoot and the one pause this clock puts before the sleep,
/// the reading's own tick, end inside that margin, and the spin carries the
/// clock the rest of the way. That overshoot, [`RUNG_TEST_OVERSHOOT`], is a
/// test input and not a measured sleep: it is as late as the latest of the
/// macOS job's 32 kills fired, 148.31 ms after its rung, behind
/// `std::thread::sleep(after)`.
#[test]
fn a_sleep_that_overshoots_inside_the_margin_does_not_make_the_kill_late() {
    let rung = std::time::Duration::from_nanos(735_527_593);
    let wait = wait_out_rung_on_a_fake_clock(rung, std::time::Duration::ZERO, RUNG_TEST_OVERSHOOT);
    // What was left at the first reading, the whole rung, less the 250 ms
    // margin; a number, for the reason the test above gives.
    assert_eq!(
        wait.sleeps,
        [std::time::Duration::from_nanos(485_527_593)],
        "the wait for {rung:?} from a clock at zero sleeps once, for the rung less the 250 ms \
         margin"
    );
    wait.assert_returned_at_first_reading_past(rung);
    let returned = *wait.readings.last().expect("the wait read the clock");
    let late = returned.saturating_sub(rung);
    assert!(
        late < RUNG_TEST_TICK,
        "the wait for {rung:?} returned at {returned:?}, {late:?} after the rung: the kill \
         after it would fire that late, as the macOS job's did"
    );
}

/// A rung the clock has already passed at the wait's first reading is
/// neither slept nor spun: the wait reads the clock once and returns.
#[test]
fn a_rung_already_passed_returns_without_waiting() {
    let rung = std::time::Duration::from_millis(1);
    let start = std::time::Duration::from_millis(3);
    let wait = wait_out_rung_on_a_fake_clock(rung, start, RUNG_TEST_OVERSHOOT);
    assert!(
        wait.sleeps.is_empty(),
        "the clock read {start:?}, past the rung {rung:?}, and the wait asked for the sleeps {:?}",
        wait.sleeps
    );
    // A spin is followed by a reading, so a single reading is no spin.
    assert_eq!(
        wait.readings,
        [start],
        "the wait reads the clock once, finds it past the rung and returns"
    );
}

/// A wait whose first reading is part-way into its rung sleeps for what is
/// left of the rung less the margin, and returns at its first reading at or
/// past the rung. Here a rung of 735.527593 ms is waited out on a fake
/// clock whose first reading is 200 ms and whose sleeps return
/// [`RUNG_TEST_OVERSHOOT`] late, a test input and not a measured sleep:
/// 535.527593 ms are left, the one sleep is for 285.527593 ms and returns
/// 101.687310 ms short of the rung, inside the 250 ms margin, and the spin
/// carries the clock the rest of the way.
///
/// `a_sleep_that_overshoots_inside_the_margin_does_not_make_the_kill_late` above
/// and `kill_git_child_waits_out_its_rung_on_the_clock_and_sleeper_it_is_given`
/// in `sampling_rungs_and_reports.rs` both start their clocks at zero, where what is
/// left is the whole rung, so a sleep planned from the whole rung passed
/// them both. From 200 ms in, that sleep returns 98.312690 ms past the rung,
/// and this test fails on it.
#[test]
fn a_wait_begun_part_way_into_its_rung_sleeps_only_for_what_is_left() {
    let rung = std::time::Duration::from_nanos(735_527_593);
    let start = std::time::Duration::from_millis(200);
    let wait = wait_out_rung_on_a_fake_clock(rung, start, RUNG_TEST_OVERSHOOT);
    // What was left at the first reading, the rung less the 200 ms the clock
    // had passed, less the 250 ms margin: a number, for the reason
    // `a_rung_inside_the_spin_margin_is_never_slept` gives.
    assert_eq!(
        wait.sleeps,
        [std::time::Duration::from_nanos(285_527_593)],
        "the wait for {rung:?} from a clock at {start:?} sleeps once, for what is left of the \
         rung less the 250 ms margin"
    );
    wait.assert_returned_at_first_reading_past(rung);
    let returned = *wait.readings.last().expect("the wait read the clock");
    let late = returned.saturating_sub(rung);
    assert!(
        late < RUNG_TEST_TICK,
        "the wait for {rung:?} from a clock at {start:?} returned at {returned:?}, {late:?} \
         after the rung: the kill after it would fire that late"
    );
}

/// `proposal_state` classifies a failed pick and writes **nothing** — not the
/// index (`decisions.effect_site_inventory.{mechanism,identity,claim_scope}`).
///
/// It takes no hooks and names no effect site, on the stated ground that it
/// "creates no object, moves no ref and touches no index". Its unmerged-entry
/// query was the porcelain `git diff`, which silently runs `update-index
/// --refresh` against the working tree first (`diff.autoRefreshIndex`, default
/// true) — and that refresh writes: measured on git 2.43,
/// `open(index.lock, O_RDWR|O_CREAT|O_EXCL)` and `rename(index.lock, index)`,
/// moving the index's hash with the 209 bytes unchanged. So the one function
/// in the manager that claims to be a pure read was writing a resource outside
/// every effect hook, which is exactly the observation the effect-site
/// inventory exists to make impossible.
///
/// Both diffs the classifier runs are inside the hashed window, so this covers
/// the `--cached` one too. The classification itself is pinned elsewhere —
/// `integrate::tests::a_conflicting_candidate_is_rejected_with_an_atomic_repair_before_any_repair_effect`
/// drives the conflict arm through this same function, and the empty arm is
/// asserted here — so a repair that bought silence by answering differently
/// would fail one of the two.
#[test]
fn the_proposal_classifier_writes_no_index_while_reading_an_empty_pick() {
    let fixture = Fixture::created("proposal-state-readonly");
    let staging = Slot::Staging { sequence: 1 };
    fixture
        .manager
        .write_intent(&mut NoHooks, &staging)
        .expect("the staging intent");
    let path = fixture
        .manager
        .add_worktree(&mut NoHooks, &staging, &fixture.head)
        .expect("the staging worktree");
    fixture
        .manager
        .proposal_cherry_pick(&mut NoHooks, &staging, &fixture.side)
        .expect("the first pick applies the side change");
    let head = git(&path, &["rev-parse", "HEAD"]);
    fixture
        .manager
        .proposal_cherry_pick(&mut NoHooks, &staging, &fixture.side)
        .expect_err("the same change a second time is an empty pick");

    age_tracked_file(&path, 1_000_000_100);
    let before = worktree_index(&path);
    let state = fixture
        .manager
        .proposal_state(&staging, &head, &fixture.side)
        .expect("the classifier reads the worktree");
    let after = worktree_index(&path);

    assert!(
        matches!(state, ProposalState::Empty),
        "an already-present change with no unmerged entry, HEAD where it was and \
         CHERRY_PICK_HEAD left behind is the empty pick: {state:?}"
    );
    assert_eq!(
        before.len(),
        after.len(),
        "the index is the same size across the read"
    );
    assert!(
        before == after,
        "a read that names no effect site rewrote the {}-byte index it was only asked to \
         classify, and answered {state:?} either way, so nothing about the answer needed the \
         write",
        before.len()
    );
}

/// Git resolves a branch or a tag called `CHERRY_PICK_HEAD` by that name, also when no pick is
/// in progress. A pick that stops before it starts stays unclassified beside one that is another
/// object than the picked commit, as an annotated tag on that commit is, and the detail names
/// both. An empty pick is still read as one beside each of them.
#[test]
fn a_cherry_pick_head_that_is_another_object_is_not_read_as_an_empty_pick() {
    for case in ["branch", "tag", "annotated-tag"] {
        let fixture = Fixture::created(&format!("pick-head-{case}"));
        let (manager, picked) = (&fixture.manager, fixture.side.as_str());
        let named = "CHERRY_PICK_HEAD";
        let made = match case {
            "branch" => vec!["branch", named, &fixture.seed],
            "tag" => vec!["tag", named, &fixture.seed],
            _ => vec!["tag", "-a", "-m", "a message", named, picked],
        };
        git(&fixture.base, &made);
        let found = git(&fixture.base, &["rev-parse", named]);
        let staging = Slot::Staging { sequence: 1 };
        manager
            .write_intent(&mut NoHooks, &staging)
            .expect("the staging intent");
        let path = manager
            .add_worktree(&mut NoHooks, &staging, &fixture.head)
            .expect("the staging worktree");

        let lock = slot_git_dir(&fixture, &staging).join("index.lock");
        write_file(&lock, b"");
        manager
            .proposal_cherry_pick(&mut NoHooks, &staging, picked)
            .expect_err("a held index stops the pick before it starts");
        super::fixture::remove_file(&lock);
        match manager.proposal_state(&staging, &fixture.head, picked) {
            Ok(ProposalState::Unclassified { detail }) => assert!(
                detail.contains(&found) && detail.contains(picked),
                "{case}: the detail names {found} and {picked}: {detail}"
            ),
            other => panic!("{case}: no pick was in progress: {other:?}"),
        }

        manager
            .proposal_cherry_pick(&mut NoHooks, &staging, picked)
            .expect("the pick applies the side change");
        let head = git(&path, &["rev-parse", "HEAD"]);
        manager
            .proposal_cherry_pick(&mut NoHooks, &staging, picked)
            .expect_err("the same change a second time is an empty pick");
        for picked in [picked.to_owned(), picked.to_uppercase()] {
            assert_eq!(
                manager
                    .proposal_state(&staging, &head, &picked)
                    .expect("the classifier reads the worktree"),
                ProposalState::Empty,
                "{case}: the empty pick of {picked}"
            );
        }
    }
}

/// A light tag, a branch or another ref called `CHERRY_PICK_HEAD` on the picked commit itself
/// resolves to the same object as a stopped pick's state. A pick that stops before it starts stays
/// unclassified beside each of them, and the detail gives the ref's full name. An empty pick is
/// still read as one beside each of them, and only for the commit that was picked.
#[test]
fn a_ref_on_the_picked_commit_itself_is_not_read_as_an_empty_pick() {
    for (case, namespace) in ["tags/", "heads/", "remotes/", ""].iter().enumerate() {
        let full = format!("refs/{namespace}CHERRY_PICK_HEAD");
        let fixture = Fixture::created(&format!("pick-head-on-the-commit-{case}"));
        let (manager, picked) = (&fixture.manager, fixture.side.as_str());
        git(&fixture.base, &["update-ref", &full, picked]);
        let staging = Slot::Staging { sequence: 1 };
        manager
            .write_intent(&mut NoHooks, &staging)
            .expect("the staging intent");
        let path = manager
            .add_worktree(&mut NoHooks, &staging, &fixture.head)
            .expect("the staging worktree");

        let lock = slot_git_dir(&fixture, &staging).join("index.lock");
        write_file(&lock, b"");
        manager
            .proposal_cherry_pick(&mut NoHooks, &staging, picked)
            .expect_err("a held index stops the pick before it starts");
        super::fixture::remove_file(&lock);
        assert_eq!(
            git(&path, &["rev-parse", "CHERRY_PICK_HEAD"]),
            picked,
            "{full}: Git resolves the name to the picked commit"
        );
        match manager.proposal_state(&staging, &fixture.head, picked) {
            Ok(ProposalState::Unclassified { detail }) => {
                assert!(detail.contains(&full), "{full}: the detail: {detail}");
            }
            other => panic!("{full}: no pick was in progress: {other:?}"),
        }

        manager
            .proposal_cherry_pick(&mut NoHooks, &staging, picked)
            .expect("the pick applies the side change");
        let head = git(&path, &["rev-parse", "HEAD"]);
        manager
            .proposal_cherry_pick(&mut NoHooks, &staging, picked)
            .expect_err("the same change a second time is an empty pick");
        for (asked, empty) in [(picked, true), (fixture.seed.as_str(), false)] {
            let state = manager
                .proposal_state(&staging, &head, asked)
                .expect("the classifier reads the worktree");
            assert_eq!(
                state == ProposalState::Empty,
                empty,
                "{full}: an empty pick beside it, asked about {asked}: {state:?}"
            );
        }
    }
}

/// The manager's worktree-inspecting reads write no index either
/// (`PR5-CONF-002`, swept).
///
/// That finding named the mechanism — Git's porcelain takes the index lock
/// opportunistically to write back a refreshed stat cache — and
/// `--no-optional-locks` was applied at the one call site it was found at.
/// Every other read through `read_only_git` kept the behaviour, and one of them
/// is reached from the residue classifier: `git status --porcelain` moves the
/// index's hash after nothing but a timestamp did, measured on git 2.43. That
/// makes the classifier's own optional lock a thing a later classification can
/// read as evidence — an `index.lock` left by a crash inside it is read as
/// proof that the interrupted `git add` never published.
#[test]
fn a_worktree_inspecting_read_writes_no_index() {
    let fixture = Fixture::created("read-only-reads");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let path = fixture.manager.slot_path(&slot);

    age_tracked_file(&path, 1_000_000_100);
    let before = worktree_index(&path);
    let unstaged = worktree_has_unstaged_changes(fixture.manager.base(), &path)
        .expect("inspect the working tree");
    let midpoint = worktree_index(&path);
    age_tracked_file(&path, 1_000_000_200);
    let staged = index_differs_from_head(fixture.manager.base(), &path).expect("inspect the index");
    let after = worktree_index(&path);
    assert!(
        before == midpoint,
        "`git status` rewrote the {}-byte index it was only asked to read",
        before.len()
    );

    assert!(
        !unstaged,
        "the fixture worktree holds exactly what its index records"
    );
    assert!(!staged, "and its index holds exactly HEAD");
    assert!(
        before == after,
        "a read that classifies residue rewrote the {}-byte index it was classifying",
        before.len()
    );
}

/// A listing that fails part-way through is an inspection failure, not the
/// end of the listing.
///
/// `fs::read_dir` yields its entries one at a time and can fail between two
/// of them; `holds_name_prefixed` reads that failure as an answer nobody has
/// rather than as "no more names" (§7). No filesystem the suite runs on fails
/// a `readdir` to order, so the listing is constructed
/// (`PR258-ERROR-ARMS-SILENCEABLE`).
#[test]
fn a_listing_that_fails_part_way_through_is_an_inspection_error_not_the_end_of_it() {
    use std::ffi::OsString;
    let name = |name: &str| -> std::io::Result<OsString> { Ok(OsString::from(name)) };
    let failure = || -> std::io::Result<OsString> {
        Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "the listing failed after its first entry",
        ))
    };

    assert!(
        matches!(
            holds_name_prefixed([name("ef0123"), name("tmp_obj_x")].into_iter(), "tmp_"),
            Ok(true)
        ),
        "a name with the prefix is found"
    );
    assert!(
        matches!(
            holds_name_prefixed([name("ef0123")].into_iter(), "tmp_"),
            Ok(false)
        ),
        "a listing without the prefix holds none"
    );
    let error = holds_name_prefixed(
        [name("ef0123"), failure(), name("tmp_obj_x")].into_iter(),
        "tmp_",
    )
    .expect_err("a failure before the name is not the end of the listing");
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    assert!(
        matches!(
            holds_name_prefixed([name("tmp_obj_x"), failure()].into_iter(), "tmp_"),
            Ok(true)
        ),
        "a name found before the failure is an answer, and the listing stops there"
    );
}

// =======================================================================
// A Git lock file a killed engine ref write left (PR8-CRASH-002)
// =======================================================================

/// A ref under this run's namespace, `refs/upstroke/runs/<run-id>/<name>`.
fn run_ref(name: &str) -> String {
    format!("{RUN_REF_ROOT}/{}/{name}", super::fixture::RUN_ID)
}

/// Where Git's files backend keeps the lock of `refname`, as
/// `WorkspaceManager::ref_lock_path` spells it.
fn lock_of(fixture: &Fixture, refname: &str) -> PathBuf {
    fixture
        .manager
        .common_git_dir
        .join(format!("{refname}.lock"))
}

/// The three primitives each reclaim the lock a killed write of their own
/// left: empty, as a kill between Git's `open` and its content write leaves
/// it, for a create; naming the value being written, as a kill between that
/// write and the publishing rename leaves it, for a swap; and empty for a
/// delete, whose lock Git never writes into.
#[test]
fn a_stale_lock_of_the_engines_own_write_is_reclaimed_by_the_write_that_retries() {
    let fixture = Fixture::created("ref-lock-reclaim");
    let name = run_ref("candidates/kalpha/1");
    let lock = lock_of(&fixture, &name);

    write_file(&lock, b"");
    fixture
        .manager
        .create_ref_zero_old(
            &mut NoHooks,
            RefSite::CreateCandidates,
            &name,
            &fixture.head,
        )
        .expect("the create reclaims the empty lock its killed predecessor left");
    assert!(!lock.exists(), "the reclaimed lock is gone");
    assert_eq!(
        fixture.manager.direct_ref_target(&name).expect("read"),
        Some(fixture.head.clone())
    );

    write_file(&lock, format!("{}\n", fixture.seed).as_bytes());
    fixture
        .manager
        .compare_and_swap_ref(
            &mut NoHooks,
            RefSite::CompareAndSwapIntegration,
            &name,
            &fixture.head,
            &fixture.seed,
        )
        .expect("the swap reclaims the lock naming the value it writes");
    assert!(!lock.exists());
    assert_eq!(
        fixture.manager.direct_ref_target(&name).expect("read"),
        Some(fixture.seed.clone())
    );

    write_file(&lock, b"");
    fixture
        .manager
        .delete_ref_expected_old(
            &mut NoHooks,
            RefSite::DeleteCandidatesRef,
            &name,
            &fixture.seed,
        )
        .expect("the delete reclaims the empty lock");
    assert!(!lock.exists());
    assert_eq!(
        fixture.manager.direct_ref_target(&name).expect("read"),
        None
    );
}

/// A lock naming anything but the value this write writes belongs to another
/// write: it is left where it is and the write refuses, saying so. For a
/// delete that is any content at all, since a deletion's lock is never
/// written into -- the ref's own current value included.
#[test]
fn a_lock_naming_another_value_is_left_and_the_write_refuses() {
    let fixture = Fixture::created("ref-lock-foreign");
    let name = run_ref("candidates/kalpha/1");
    fixture
        .manager
        .create_ref_zero_old(
            &mut NoHooks,
            RefSite::CreateCandidates,
            &name,
            &fixture.head,
        )
        .expect("create");
    let lock = lock_of(&fixture, &name);

    write_file(&lock, format!("{}\n", fixture.side).as_bytes());
    let error = fixture
        .manager
        .compare_and_swap_ref(
            &mut NoHooks,
            RefSite::CompareAndSwapIntegration,
            &name,
            &fixture.head,
            &fixture.seed,
        )
        .expect_err("a lock naming a third value is not this write's");
    assert!(
        error
            .to_string()
            .contains("names a value this write would not produce"),
        "{error}"
    );
    assert!(lock.exists(), "left in place");
    assert_eq!(
        fixture.manager.direct_ref_target(&name).expect("read"),
        Some(fixture.head.clone()),
        "the ref is untouched"
    );

    write_file(&lock, format!("{}\n", fixture.head).as_bytes());
    let error = fixture
        .manager
        .delete_ref_expected_old(
            &mut NoHooks,
            RefSite::DeleteCandidatesRef,
            &name,
            &fixture.head,
        )
        .expect_err(
            "a deletion writes nothing into its lock, so a lock with content is not a deletion's",
        );
    assert!(
        error
            .to_string()
            .contains("names a value this write would not produce"),
        "{error}"
    );
    assert!(lock.exists());
    assert_eq!(
        fixture.manager.direct_ref_target(&name).expect("read"),
        Some(fixture.head.clone())
    );

    // A lock longer than any object id and its newline is read only as far as
    // the bound and is then, whatever follows, not this write's.
    write_file(&lock, &vec![b'a'; 4096]);
    let error = fixture
        .manager
        .compare_and_swap_ref(
            &mut NoHooks,
            RefSite::CompareAndSwapIntegration,
            &name,
            &fixture.head,
            &fixture.seed,
        )
        .expect_err("a long lock is not this write's");
    assert!(
        error
            .to_string()
            .contains("names a value this write would not produce"),
        "{error}"
    );
    assert!(lock.exists());
}

/// A lock on a ref outside the run's namespace, offered to a namespace site,
/// is nothing this manager reasons about: it is left exactly as before, and
/// Git refuses the write on it as Git always did.
#[test]
fn a_lock_outside_the_run_namespace_is_left_for_git_to_refuse() {
    let fixture = Fixture::created("ref-lock-elsewhere");
    for name in [
        "refs/upstroke/runs/01KZSOMEOTHERRUN0000000000/candidates/kalpha/1",
        "refs/heads/elsewhere",
    ] {
        let lock = lock_of(&fixture, name);
        write_file(&lock, b"");
        let error = fixture
            .manager
            .create_ref_zero_old(&mut NoHooks, RefSite::CreateCandidates, name, &fixture.head)
            .expect_err("Git refuses on the lock, as before");
        assert!(
            matches!(&error, UpstrokeError::Git { message } if message.contains(".lock")),
            "{name}: Git's own refusal, naming the lock: {error}"
        );
        assert!(lock.exists(), "{name}: the lock was not touched");
        assert_eq!(
            fixture.manager.direct_ref_target(name).expect("read"),
            None,
            "{name}: nothing was created"
        );
    }
}

/// PR819-LOG-NAMED-REF-DELETES-A-LOCK-FILE: Foreign names are ineligible for lock reclamation. A valid
/// foreign `refs/` name can still be updated by Git when its other conditions hold. The names here
/// are refused, by the prefix check outside `refs/` and by Git below it, and each lock file stays.
#[test]
fn a_ref_name_that_is_not_the_runs_own_costs_no_lock_file() {
    let fixture = Fixture::created("ref-lock-other-name");
    let outside = fixture.root.join("outside").join("victim");
    let absolute = outside.to_str().expect("a path in UTF-8").to_owned();
    let out_of_the_run = run_ref("../../../../../../outside/victim");
    let backslash = run_ref("a\\victim");
    let empty = run_ref("/victim");
    for (site, name) in [
        (RefSite::CreateIntegration, absolute.as_str()),
        (RefSite::CreateIntegration, "../../outside/victim"),
        (RefSite::CreateIntegration, "refs/heads/elsewhere"),
        (RefSite::CreateIntegration, out_of_the_run.as_str()),
        (RefSite::CreateCandidates, out_of_the_run.as_str()),
        (RefSite::CreateCandidates, backslash.as_str()),
        (RefSite::CreateCandidates, empty.as_str()),
    ] {
        let lock = lock_of(&fixture, name);
        write_file(&lock, b"");
        let error = fixture
            .manager
            .create_ref_zero_old(&mut NoHooks, site, name, &fixture.head)
            .expect_err("the name or the lock is refused");
        assert!(lock.exists(), "{name}: the lock file is gone");
        if name.starts_with("refs/") {
            assert!(
                matches!(&error, UpstrokeError::Git { .. }),
                "{name}: Git's own refusal: {error}"
            );
        } else {
            assert!(
                error.to_string().contains("must begin with `refs/`"),
                "{name}: {error}"
            );
        }
    }
}

/// PR819-LOG-NAMED-PIN-DELETES-A-BRANCH: a read, a create, a swap and a delete of `HEAD` are refused by
/// the prefix check, and the detached `HEAD` file stays as it was.
#[test]
fn a_ref_name_outside_refs_is_refused_and_head_stays() {
    let fixture = Fixture::created("ref-outside-refs");
    git(&fixture.base, &["checkout", "-q", "--detach"]);
    let manager = &fixture.manager;
    let head_file = manager.common_git_dir().join("HEAD");
    let before = fs::read_to_string(&head_file).expect("the HEAD file");
    assert_eq!(
        before.trim(),
        fixture.head,
        "the premise: HEAD is detached at the commit the log would name"
    );
    let calls: [(&str, Result<(), UpstrokeError>); 4] = [
        ("read", manager.direct_ref_target("HEAD").map(drop)),
        (
            "create",
            manager.create_ref_zero_old(
                &mut NoHooks,
                RefSite::CreateCandidates,
                "HEAD",
                &fixture.head,
            ),
        ),
        (
            "swap",
            manager.compare_and_swap_ref(
                &mut NoHooks,
                RefSite::CompareAndSwapIntegration,
                "HEAD",
                &fixture.head,
                &fixture.head,
            ),
        ),
        (
            "delete",
            manager.delete_ref_expected_old(
                &mut NoHooks,
                RefSite::DeletePreparedPin,
                "HEAD",
                &fixture.head,
            ),
        ),
    ];
    assert_eq!(
        fs::read_to_string(&head_file).ok().as_deref(),
        Some(before.as_str()),
        "the HEAD file is as it was"
    );
    for (call, answer) in calls {
        let refused = answer.expect_err(call).to_string();
        assert!(
            refused.ends_with("ref name `HEAD` must begin with `refs/`"),
            "{call}: {refused}"
        );
    }
}

/// PR819-LOG-NAMED-COMMIT-ID-IS-A-GIT-OPTION: Checks the refusal and the target state for
/// option-shaped operands in the diff, pick and worktree-add APIs.
#[test]
fn a_recorded_commit_that_is_an_option_never_reaches_git() {
    type Call<'a> = Box<dyn Fn() -> Result<(), UpstrokeError> + 'a>;
    let fixture = Fixture::created("commit-is-an-option");
    let manager = &fixture.manager;
    let head = fixture.head.as_str();
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let unmade = fixture.task("beta", 1);
    manager
        .write_intent(&mut NoHooks, &unmade)
        .expect("the intent");
    let notes = fixture.root.join("notes-of-the-user.txt");
    write_file(&notes, b"one\ntwo\n");
    let output = format!("--output={}", notes.display());
    let output = output.as_str();
    let calls: Vec<(&str, &str, Call<'_>)> = vec![
        (
            "the `parent` of `candidate_diff`",
            output,
            Box::new(|| manager.candidate_diff(&slot, output, head).map(drop)),
        ),
        (
            "the `tree` of `candidate_diff`",
            output,
            Box::new(|| manager.candidate_diff(&slot, head, output).map(drop)),
        ),
        (
            "the `base` of `changed_paths`",
            output,
            Box::new(|| manager.changed_paths(&slot, output).map(drop)),
        ),
        (
            "the `commit` of `proposal_cherry_pick`",
            output,
            Box::new(|| {
                manager
                    .proposal_cherry_pick(&mut NoHooks, &slot, output)
                    .map(drop)
            }),
        ),
        (
            "the `commit` of `repair_materialize`",
            output,
            Box::new(|| {
                manager
                    .repair_materialize(&mut NoHooks, &slot, output)
                    .map(drop)
            }),
        ),
        (
            "add_worktree",
            "--no-checkout",
            Box::new(|| {
                manager
                    .add_worktree(&mut NoHooks, &unmade, "--no-checkout")
                    .map(drop)
            }),
        ),
    ];
    for (call, value, run) in calls {
        let refused = run().expect_err(call).to_string();
        let says = if call == "add_worktree" {
            format!(
                "checkout argument `{value}` begins with `-`. Of such arguments, only `-` alone \
                 passes this check"
            )
        } else {
            format!("refusing `{value}` as {call}: it is not a full hexadecimal object id")
        };
        assert!(refused.contains(&says), "{call}: {refused}");
        assert_eq!(
            fs::read_to_string(&notes).expect("the user's file"),
            "one\ntwo\n",
            "{call}"
        );
    }
    assert!(!manager.slot_path(&unmade).exists(), "no worktree was made");
}

/// PR819-PUBLIC-REVISION-COMPATIBILITY and PR819-OBJECT-ID-WRONG-FORMAT: Exercises `HEAD`, null
/// IDs, opposite-width branch names and native-width IDs in SHA-1 and SHA-256 repositories.
#[test]
fn a_revision_is_taken_by_its_full_object_id_and_not_as_head() {
    let fixtures = [
        (Fixture::created("revision-sha1"), 64),
        (Fixture::created_sha256("revision-sha256"), 40),
    ]
    .map(|(fixture, other_len)| {
        let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
        let staging = Slot::Staging { sequence: 1 };
        let manager = &fixture.manager;
        manager
            .write_intent(&mut NoHooks, &staging)
            .expect("the staging intent");
        manager
            .add_worktree(&mut NoHooks, &staging, &fixture.head)
            .expect("the staging worktree");
        let other: String = "0123456789abcdef".chars().cycle().take(other_len).collect();
        git(&fixture.base, &["branch", &other, &fixture.side]);
        assert_eq!(
            git(&fixture.base, &["rev-parse", "--verify", &other]),
            fixture.side,
            "the premise: Git resolves the other format's length as a branch"
        );
        (fixture, slot, staging, other)
    });

    let mut wrong: Vec<String> = Vec::new();
    for (fixture, slot, staging, other) in &fixtures {
        let manager = &fixture.manager;
        let side = fixture.side.as_str();
        let null = "0".repeat(side.len());
        for (value, why) in [
            ("HEAD", "it is not a full hexadecimal object id"),
            (
                other.as_str(),
                "its length does not match the repository's storage format",
            ),
            (
                null.as_str(),
                "it is the null object id, which names no object",
            ),
        ] {
            let answers = [
                (
                    "the `parent` of `candidate_diff`",
                    manager.candidate_diff(slot, value, side).map(drop),
                ),
                (
                    "the `tree` of `candidate_diff`",
                    manager.candidate_diff(slot, side, value).map(drop),
                ),
                (
                    "the `base` of `changed_paths`",
                    manager.changed_paths(slot, value).map(drop),
                ),
                (
                    "the `base` of `changed_paths`",
                    manager
                        .changed_paths_pausing(&mut NoHooks, slot, value)
                        .map(drop),
                ),
                (
                    "the `commit` of `proposal_cherry_pick`",
                    manager
                        .proposal_cherry_pick(&mut NoHooks, staging, value)
                        .map(drop),
                ),
                (
                    "the `commit` of `repair_materialize`",
                    manager
                        .repair_materialize(&mut NoHooks, slot, value)
                        .map(drop),
                ),
            ];
            for (call, answer) in answers {
                let says = format!("refusing `{value}` as {call}: {why}");
                match answer {
                    Err(refused @ UpstrokeError::Refused { .. })
                        if refused.to_string().contains(&says) => {}
                    other => wrong.push(format!("{call} at `{value}`: {other:?}")),
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "not refused as they should be: {wrong:#?}"
    );

    for (fixture, slot, staging, _) in &fixtures {
        let manager = &fixture.manager;
        let side = fixture.side.as_str();
        let diff = manager
            .candidate_diff(slot, &fixture.head, side)
            .expect("a diff between two full ids");
        assert!(diff.contains("c.txt"), "{diff}");
        for changed in [
            manager.changed_paths(slot, &fixture.seed),
            manager.changed_paths_pausing(&mut NoHooks, slot, &fixture.seed),
        ] {
            let changed = changed.expect("the changed paths since a full id");
            let changed: Vec<&str> = changed
                .prefixes()
                .expect("decoded")
                .iter()
                .map(GitPath::as_str)
                .collect();
            assert_eq!(changed, ["b.txt"]);
        }
        let proposal = manager
            .proposal_cherry_pick(&mut NoHooks, staging, side)
            .expect("a cherry-pick of a full id");
        let staged = manager.slot_path(staging);
        assert_eq!(git(&staged, &["rev-parse", "HEAD"]), proposal);
        assert_eq!(
            manager
                .repair_materialize(&mut NoHooks, slot, side)
                .expect("a full id materialized"),
            Materialized::Clean
        );
    }
}

/// PR819-CHANGED-PATHS-AMBIGUOUS-BASE: an untracked file in the slot has the base's full ID as its
/// name. Both methods read the base as the revision.
#[test]
fn the_changed_paths_are_read_beside_a_file_named_like_the_base() {
    let fixture = Fixture::created("base-file-name");
    let manager = &fixture.manager;
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let path = manager.slot_path(&slot);
    write_file(&path.join("staged.txt"), b"staged\n");
    git(&path, &["add", "--", "staged.txt"]);
    write_file(&path.join(&fixture.head), b"untracked\n");

    let read = [
        manager.changed_paths(&slot, &fixture.head),
        manager.changed_paths_pausing(&mut NoHooks, &slot, &fixture.head),
    ]
    .map(|answer| {
        let paths = answer.map_err(|error| error.to_string())?;
        let paths = paths.prefixes().expect("decoded").iter();
        Ok::<_, String>(
            paths
                .map(|path| path.as_str().to_owned())
                .collect::<Vec<_>>(),
        )
    });
    let staged = || Ok(vec!["staged.txt".to_owned()]);
    assert_eq!(read, [staged(), staged()]);
}

/// Records the site and the phase of each hook.
struct Phases(Vec<(EffectSiteId, HookPhase)>);

impl EffectHooks for Phases {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        self.0.push((site, phase));
        Injection::Proceed
    }

    fn refusal_cause(&self) -> Option<String> {
        None
    }
}

/// PR819-OBJECT-ID-WRONG-FORMAT at a slot that is missing, and at one that is a directory link no
/// registration names. The storage format is that of the manager's repository, so an ID of the
/// other width is refused before the mutation hook. One of the repository's width reaches the
/// registry check behind that hook.
#[test]
fn a_pick_at_a_missing_or_linked_slot_checks_the_width_before_the_registry() {
    for linked in [false, true] {
        let fixture = Fixture::created("pick-slot");
        let manager = &fixture.manager;
        let elsewhere = fixture.root.join("elsewhere");
        create_dir(&elsewhere);
        let other = "0123456789abcdef".repeat(4);
        for (site, slot) in [
            (
                ObjectSite::ProposalCherryPick,
                Slot::Staging { sequence: 1 },
            ),
            (ObjectSite::RepairMaterialize, fixture.task("alpha", 1)),
        ] {
            let path = manager.slot_path(&slot);
            if linked {
                create_dir(path.parent().expect("a parent"));
                plant_directory_link(&elsewhere, &path);
            }
            let picked = |commit: &str| {
                let mut hooks = Phases(Vec::new());
                let answered = if site == ObjectSite::ProposalCherryPick {
                    manager
                        .proposal_cherry_pick(&mut hooks, &slot, commit)
                        .map(drop)
                } else {
                    manager
                        .repair_materialize(&mut hooks, &slot, commit)
                        .map(drop)
                };
                (answered.expect_err("no slot").to_string(), hooks.0)
            };

            let (refused, phases) = picked(&other);
            assert!(
                refused.contains("its length does not match the repository's storage format"),
                "{site:?}, linked {linked}: {refused}"
            );
            assert_eq!(phases, [], "{site:?}, linked {linked}: {refused}");

            let (refused, phases) = picked(&fixture.side);
            let says = if linked {
                "on the chain is a symlink or reparse point"
            } else {
                "is not used: the check of its worktree registration failed"
            };
            assert!(
                refused.contains(says),
                "{site:?}, linked {linked}: {refused}"
            );
            let before = (EffectSiteId::Object(site), HookPhase::Before);
            assert_eq!(phases, [before], "{site:?}, linked {linked}: {refused}");
        }
        assert!(
            fs::read_dir(&elsewhere)
                .expect("the folder")
                .next()
                .is_none(),
            "linked {linked}: the folder behind the link is as it was"
        );
    }
}

/// The two integration sites can reclaim a stale lock on the run's branch,
/// `refs/heads/upstroke/run-<id>`, which lies outside the namespace.
#[test]
fn the_integration_sites_reclaim_a_stale_lock_on_the_recorded_integration_ref() {
    let fixture = Fixture::created("ref-lock-integration");
    let name = format!("refs/heads/upstroke/run-{}", super::fixture::RUN_ID);
    let lock = lock_of(&fixture, &name);

    write_file(&lock, b"");
    fixture
        .manager
        .create_ref_zero_old(
            &mut NoHooks,
            RefSite::CreateIntegration,
            &name,
            &fixture.head,
        )
        .expect("the integration ref's create reclaims its stale lock");
    assert!(!lock.exists());

    write_file(&lock, fixture.seed.as_bytes());
    fixture
        .manager
        .compare_and_swap_ref(
            &mut NoHooks,
            RefSite::CompareAndSwapIntegration,
            &name,
            &fixture.head,
            &fixture.seed,
        )
        .expect("the integration ref's swap reclaims a lock naming the value it writes");
    assert!(!lock.exists());
    assert_eq!(
        fixture.manager.direct_ref_target(&name).expect("read"),
        Some(fixture.seed.clone())
    );

    // The same name offered to a namespace site is outside that site's
    // namespace, and is left for Git.
    write_file(&lock, b"");
    let error = fixture
        .manager
        .delete_ref_expected_old(
            &mut NoHooks,
            RefSite::DeleteCandidatesRef,
            &name,
            &fixture.seed,
        )
        .expect_err("a namespace site does not reclaim outside the namespace");
    assert!(
        matches!(&error, UpstrokeError::Git { .. }),
        "Git's own refusal: {error}"
    );
    assert!(lock.exists());
}

/// With the ref in `packed-refs`, a `git pack-refs --prune` may be holding
/// the lock at this instant and nothing the repository records says
/// otherwise, so the lock is left and the write refuses -- and once an
/// operator has removed it, the swap writes the loose ref over the packed
/// copy as any swap of a packed ref does.
#[test]
fn a_stale_lock_on_a_packed_ref_is_left_and_the_write_refuses() {
    let fixture = Fixture::created("ref-lock-packed");
    let name = run_ref("candidates/kalpha/1");
    fixture
        .manager
        .create_ref_zero_old(
            &mut NoHooks,
            RefSite::CreateCandidates,
            &name,
            &fixture.head,
        )
        .expect("create");
    git(&fixture.base, &["pack-refs", "--all"]);
    assert!(
        !fixture.manager.common_git_dir.join(&name).exists(),
        "pack-refs packed the ref and pruned its loose file"
    );
    assert_eq!(
        fixture
            .manager
            .packed_ref_value(&name)
            .expect("read packed-refs"),
        Some(fixture.head.clone()),
        "and the packed file names it"
    );

    let lock = lock_of(&fixture, &name);
    write_file(&lock, b"");
    let error = fixture
        .manager
        .compare_and_swap_ref(
            &mut NoHooks,
            RefSite::CompareAndSwapIntegration,
            &name,
            &fixture.head,
            &fixture.seed,
        )
        .expect_err("a lock on a packed ref may be a prune's");
    assert!(
        error.to_string().contains("the ref is in packed-refs"),
        "{error}"
    );
    assert!(lock.exists(), "left in place");
    assert_eq!(
        fixture.manager.direct_ref_target(&name).expect("read"),
        Some(fixture.head.clone()),
        "the ref is untouched"
    );

    super::fixture::remove_file(&lock);
    fixture
        .manager
        .compare_and_swap_ref(
            &mut NoHooks,
            RefSite::CompareAndSwapIntegration,
            &name,
            &fixture.head,
            &fixture.seed,
        )
        .expect("with the lock gone the swap writes the loose ref");
    assert_eq!(
        fixture.manager.direct_ref_target(&name).expect("read"),
        Some(fixture.seed.clone())
    );
}

/// `packed-refs` is read as Git writes it: the `# pack-refs with:` header and
/// the `^<peeled>` lines are skipped, every other line is `<id> <refname>`,
/// an absent file and an absent name both read as nothing.
#[test]
fn packed_refs_is_read_as_git_writes_it() {
    let fixture = Fixture::created("packed-refs-read");
    let packed = fixture.manager.common_git_dir.join("packed-refs");
    let name = run_ref("candidates/kalpha/1");
    assert_eq!(
        fixture.manager.packed_ref_value(&name).expect("no file"),
        None
    );
    write_file(
        &packed,
        format!(
            "# pack-refs with: peeled fully-peeled sorted \n{} refs/heads/main\n{} refs/tags/v1\n^{}\n{} {name}\n",
            fixture.head, fixture.side, fixture.seed, fixture.seed
        )
        .as_bytes(),
    );
    assert_eq!(
        fixture.manager.packed_ref_value(&name).expect("read"),
        Some(fixture.seed.clone())
    );
    assert_eq!(
        fixture
            .manager
            .packed_ref_value("refs/heads/main")
            .expect("read"),
        Some(fixture.head.clone())
    );
    assert_eq!(
        fixture
            .manager
            .packed_ref_value(&run_ref("candidates/kalpha/2"))
            .expect("read"),
        None,
        "a name the file does not list"
    );
    assert_eq!(
        fixture
            .manager
            .packed_ref_value(&fixture.seed)
            .expect("read"),
        None,
        "a peeled line is not a ref"
    );
}

/// The check a swap runs after it reclaimed a lock: `packed-refs` now holding
/// the ref at anything but the value just written means a `pack-refs` ran
/// during the reclaim, and its prune may remove the loose ref, so the swap is
/// refused rather than recorded. The same file holding the new value, or
/// nothing, is no such sign.
#[test]
fn a_swap_that_reclaimed_a_lock_refuses_when_packed_refs_then_holds_the_ref_elsewhere() {
    let fixture = Fixture::created("packed-refs-post-check");
    let packed = fixture.manager.common_git_dir.join("packed-refs");
    let name = run_ref("candidates/kalpha/1");

    fixture
        .manager
        .refuse_if_repacked_elsewhere(&name, &fixture.seed)
        .expect("no packed file, nothing to refuse");

    write_file(
        &packed,
        format!(
            "# pack-refs with: peeled fully-peeled sorted \n{} {name}\n",
            fixture.seed
        )
        .as_bytes(),
    );
    fixture
        .manager
        .refuse_if_repacked_elsewhere(&name, &fixture.seed)
        .expect("packed at the value just written: a pack-refs that ran after the swap");

    write_file(
        &packed,
        format!(
            "# pack-refs with: peeled fully-peeled sorted \n{} {name}\n",
            fixture.head
        )
        .as_bytes(),
    );
    let error = fixture
        .manager
        .refuse_if_repacked_elsewhere(&name, &fixture.seed)
        .expect_err("packed at the old value: a pack-refs that ran during the reclaim");
    let text = error.to_string();
    assert!(text.contains("packed-refs now holds it"), "{text}");
    assert!(
        text.contains(&fixture.head),
        "names the packed value: {text}"
    );
    assert!(text.contains(&fixture.seed), "and the one written: {text}");
}

/// Every `git update-ref` this module runs hands its child the run's cleanup
/// lease, and it is the one place the module spells that command: the
/// liveness fact `reclaim_own_ref_lock` rests on is made by the same
/// function that makes the write.
#[test]
fn the_one_update_ref_spawn_gives_its_child_the_cleanup_lease() {
    let sources = this_modules_sources();
    assert!(
        sources
            .iter()
            .any(|(file, _)| file == Path::new("workspace_manager/refs.rs")),
        "the census covers the Ref funnel child module"
    );
    let lease_calls: usize = sources
        .iter()
        .map(|(_, source)| {
            crate::effects::production_code(source)
                .matches("hold_cleanup_lease_for_child(")
                .count()
        })
        .sum();
    assert_eq!(
        lease_calls, 1,
        "the lease is handed to exactly one child across this module"
    );
    let update_ref_runners: Vec<&str> = sources
        .iter()
        .filter_map(|(_, source)| {
            let start = source.find("    fn update_ref(&self, args: &[&str])")?;
            let body = &source[start..];
            let end = body.find("\n    }\n").expect("the end of its body");
            Some(&body[..end])
        })
        .collect();
    assert_eq!(
        update_ref_runners.len(),
        1,
        "exactly one update-ref runner in this module"
    );
    let body = update_ref_runners[0];
    assert!(
        body.contains("hold_cleanup_lease_for_child("),
        "and that child is the update-ref"
    );
    assert!(
        body.contains("OsString::from(\"update-ref\")"),
        "which this function spells"
    );
    let update_ref_literals: Vec<String> = sources
        .iter()
        .flat_map(|(file, source)| {
            let region = crate::effects::production_region(source);
            region
                .lines()
                .filter(|line| !line.trim_start().starts_with("//"))
                .filter(|line| line.contains("\"update-ref\""))
                .map(move |line| format!("{}: {line}", file.display()))
                .collect::<Vec<_>>()
        })
        .collect();
    assert_eq!(
        update_ref_literals.len(),
        1,
        "and nothing else in the module spells \"update-ref\": {update_ref_literals:#?}"
    );
}

// ---------------------------------------------------------------------------
// #329: the tolerant registry access
// (`48f2af7a:reviews/2026-10-01-pr11-follow-up-b-record.md`, §5 to §9).
// ---------------------------------------------------------------------------

/// B16 (the record's §9.33): a [`super::RegistryClock`] reaches only the
/// accesses of its own repository; it stands still while the host's time
/// passes and moves by exactly what it is moved by; nested guards share it,
/// and it goes with its last guard, on an unwinding as on a return. It takes
/// only its table's lock: nothing of it waits. That it goes is read from its
/// table, its entry absent after each last guard (B17-1, the record's §9.34).
#[test]
fn a_registry_clock_reaches_only_its_own_repository_and_goes_with_its_last_guard() {
    let (_tree, held) = contract_key("registry-clock-held");
    let (_other_tree, other) = contract_key("registry-clock-other");
    let before = std::time::Instant::now();
    let clock = super::RegistryClock::hold(&held);
    let reading = clock.now();
    assert!(
        reading >= before,
        "it starts at the monotonic clock's reading"
    );
    std::thread::sleep(std::time::Duration::from_millis(2));
    assert_eq!(
        super::registry_now(&held),
        reading,
        "it stands still while the host's time passes"
    );
    assert!(
        super::registry_now(&other) >= reading + std::time::Duration::from_millis(2),
        "another repository's accesses read the monotonic clock"
    );
    clock.advance(REGISTRY_ACCESS_DEADLINE);
    assert_eq!(
        super::registry_now(&held),
        reading + REGISTRY_ACCESS_DEADLINE,
        "it moves by exactly what it is moved by"
    );
    let nested = super::RegistryClock::hold(&held);
    assert_eq!(nested.now(), clock.now(), "a nested guard shares the clock");
    drop(clock);
    assert_eq!(
        nested.now(),
        reading + REGISTRY_ACCESS_DEADLINE,
        "the clock stays while a guard lives"
    );
    drop(nested);
    assert!(
        !clock_entry_stands(&held),
        "with its last guard gone, its repository's clock entry is gone"
    );
    let after = std::time::Instant::now();
    assert!(
        super::registry_now(&held) >= after,
        "with its last guard gone, its repository's accesses read the monotonic clock again"
    );
    let unwound = std::panic::catch_unwind(|| {
        let _clock = super::RegistryClock::hold(&held);
        panic!("a test that holds a clock fails");
    });
    assert!(unwound.is_err(), "the holder unwound");
    assert!(
        !clock_entry_stands(&held),
        "a guard dropped by an unwinding takes its clock's entry with it"
    );
    let later = std::time::Instant::now();
    assert!(
        super::registry_now(&held) >= later,
        "a guard dropped by an unwinding takes its clock with it"
    );
}

/// T4 (record §5.5, §6.4): a veto that answers `Return` after the first
/// failure returns that failure exactly as the attempt returned it, after one
/// attempt, the veto asked once and nothing counted as contended.
#[test]
fn a_registry_access_returns_a_vetoed_failure_unchanged_after_one_attempt() {
    let (_tree, key) = contract_key("registry-access-veto");
    let mut asked = 0_u32;
    let mut made = 0_u32;
    let result: Result<(), _> = tolerant_registry_access(
        &key,
        RegistryHold::Unheld,
        &mut crate::workspace_manager::sleep_for,
        &mut || {
            asked += 1;
            Again::Return
        },
        &mut || {
            made += 1;
            Err(attempt_failed(made))
        },
    );
    match result {
        Err(UpstrokeError::Git { message }) => assert_eq!(message, "attempt 1 failed"),
        other => panic!("a vetoed failure is returned as the attempt returned it: {other:?}"),
    }
    assert_eq!((made, asked), (1, 1), "one attempt, the veto asked once");
    assert_eq!(contended_attempts(&key), 0, "`Return` is not an `Attempt`");
}

/// T4: an access whose every attempt fails refuses at its deadline as a
/// registry refusal, never as Git state, naming the store, the deadline, the
/// attempt count and the last failure; every failure answered `Attempt` and was
/// counted, the last one included. The final attempt is the first that begins
/// at or after the deadline (§6.4, step 7): with attempts that take no time it
/// follows the sleep the deadline cut short, and the backoff fits sixteen in
/// 500 ms.
///
/// **On its repository's test clock** (the record's §9.33, B16): the deadline
/// and `took` are that [`super::RegistryClock`]'s readings, which only the
/// waits the access asks for move, so a stall of the host before the first
/// attempt makes that attempt no later on it. Wall time is held twice: to the
/// containment, and, as before, to the deadline and 5 s; a long enough stall of
/// the host can trip either. A refusal no earlier than the deadline in wall
/// time stays a real repository's
/// (`a_list_over_a_registration_half_written_refuses_at_its_deadline_and_is_never_git_state`).
#[test]
fn a_registry_access_that_always_fails_refuses_at_its_deadline_naming_the_count_and_the_last_failure()
 {
    let (_tree, key) = contract_key("registry-access-deadline");
    let clock = super::RegistryClock::hold(&key);
    let wall = std::time::Instant::now();
    let mut made = 0_u32;
    let started = clock.now();
    let result: Result<(), _> = tolerant_registry_access(
        &key,
        RegistryHold::Unheld,
        &mut clock_pause(&clock, wall),
        &mut || Again::Attempt,
        &mut || {
            contained(wall, "an attempt");
            made += 1;
            Err(attempt_failed(made))
        },
    );
    let took = clock.now().saturating_duration_since(started);
    let ran = wall.elapsed();
    contained(wall, "the refusal");
    let message = registry_refusal(result, "an access that always fails");
    assert!(
        ran < REGISTRY_ACCESS_DEADLINE + std::time::Duration::from_secs(5),
        "and within the deadline and 5 s of wall time: {ran:?}"
    );
    assert!(
        took >= REGISTRY_ACCESS_DEADLINE,
        "it refused only at its deadline, {REGISTRY_ACCESS_DEADLINE:?}: it took {took:?}"
    );
    assert!(
        took < REGISTRY_ACCESS_DEADLINE + std::time::Duration::from_secs(5),
        "and returned by the deadline plus its last attempt and veto, which take no time here: \
         {took:?}"
    );
    assert!(
        (2..=16).contains(&made),
        "the backoff of 1 ms doubling to 50 ms makes at most sixteen attempts in 500 ms, the \
         final one included: {made}"
    );
    assert!(
        message.contains(&key.join("worktrees").display().to_string())
            && message.contains(&format!("{REGISTRY_ACCESS_DEADLINE:?}"))
            && message.contains(&format!("{made} attempt(s)"))
            && message.ends_with(&format!("git error: attempt {made} failed")),
        "the refusal names the store, the deadline, the count and the last failure: {message}"
    );
    assert_eq!(
        contended_attempts(&key),
        usize::try_from(made).expect("a count fits"),
        "every failure answered `Attempt`, and each was counted"
    );
}
