#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

/// The digest is pinned against values computed **outside this program**,
/// from the packet's formula, so the function is never its own oracle.
///
/// `decisions.workspace_candidates.execution_root`: "repo_key v1 =
/// hex16(sha256('upstroke-repo-key-v1' NUL canonical common git dir bytes))".
///
/// Independently computed with:
/// `python3 -c "import hashlib;
///  print(hashlib.sha256(b'upstroke-repo-key-v1\x00' + P).hexdigest()[:16])"`
#[test]
fn the_repo_key_is_the_packets_digest_and_not_a_neighbouring_one() {
    assert_eq!(
        repo_key_v1(Path::new("/srv/upstroke/.git")),
        "fb0df4eb6c4a32c7",
        "the digest of the packet's own formula"
    );
    assert_eq!(
        repo_key_v1(Path::new("/srv/upstroke/.git/")),
        "8d01d05e9d96ec4b",
        "a trailing separator is different bytes and must be a different key"
    );
    assert_eq!(
        repo_key_v1(Path::new(r"C:\repos\upstroke\.git")),
        "a6a151c73796e709",
        "a Windows-shaped path hashes its own bytes on either platform"
    );

    // The two neighbouring formulas a transcription slip produces: the
    // domain prefix dropped, and the NUL separator dropped. Neither may be
    // what the function computes.
    assert_ne!(
        repo_key_v1(Path::new("/srv/upstroke/.git")),
        "85185d58540dc79c",
        "the NUL separator is part of the formula"
    );
    assert_ne!(
        repo_key_v1(Path::new("/srv/upstroke/.git")),
        "c2ed95c96b45a16d",
        "the domain prefix is `upstroke-repo-key-v1`"
    );

    // hex16 is sixteen hexadecimal characters, and it is a prefix of the
    // full digest rather than a fold of it.
    let key = repo_key_v1(Path::new("/srv/upstroke/.git"));
    assert_eq!(key.len(), 16);
    assert!(key.bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert!("fb0df4eb6c4a32c75b6a8adf8ad24da6752f85b84a984a0ac8b89163527c849d".starts_with(&key));
}

#[cfg(unix)]
#[test]
fn the_repo_key_hashes_path_bytes_a_string_cannot_carry() {
    use std::os::unix::ffi::OsStringExt as _;
    let path = PathBuf::from(OsString::from_vec(b"/tmp/\xff\xfe/.git".to_vec()));
    assert_eq!(
        repo_key_v1(&path),
        "d43422329d1de7f3",
        "a repository path is bytes on Unix, and the key is over those bytes"
    );
}

/// The property no digest constant can pin: the key is taken over the
/// *common* git dir, so two linked worktrees of one repository agree and
/// two repositories differ.
#[test]
fn the_repo_key_is_the_repositorys_and_not_the_worktrees() {
    let fixture = Fixture::created("repokey-common");
    let linked = fixture.root.join("linked");
    git(
        &fixture.base,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            &linked.to_string_lossy(),
            &fixture.head,
        ],
    );
    let from_linked = WorkspaceManager::derive(
        &linked,
        &fixture.private,
        "01KZSWEEP00000000000000002",
        "inc-1",
    )
    .expect("derive");
    assert_eq!(
        from_linked.repo_key(),
        fixture.manager.repo_key(),
        "a linked worktree of the same repository has the same common git dir"
    );

    let other = Fixture::new("repokey-other");
    assert_ne!(
        other.manager.repo_key(),
        fixture.manager.repo_key(),
        "a different repository has a different common git dir"
    );

    git(
        &fixture.base,
        &["worktree", "remove", "--force", &linked.to_string_lossy()],
    );
}

#[test]
fn the_execution_root_is_the_path_the_packet_names() {
    let fixture = Fixture::new("root-shape");
    // `strip_verbatim` on the canonical root, not the raw canonical root:
    // on Windows `fs::canonicalize` answers `\\?\C:\...`, which Git cannot
    // open, so the recorded root is the Win32 spelling of the same
    // directory. The expected value is built from the packet's own formula
    // — `<private_root>/workspaces/<repo_key>/<run_id>` — rather than from
    // the manager.
    let expected = strip_verbatim(
        fixture
            .private
            .canonicalize()
            .expect("canonical private root"),
    )
    .join("workspaces")
    .join(fixture.manager.repo_key())
    .join(super::fixture::RUN_ID);
    assert_eq!(fixture.manager.execution_root(), expected.as_path());
    assert!(
        !fixture
            .manager
            .execution_root()
            .to_string_lossy()
            .contains("\\\\?\\"),
        "the recorded root is a path Git can open"
    );
}

#[test]
fn the_execution_root_is_pruned_only_when_it_is_empty() {
    let fixture = Fixture::created("root-prune");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    assert!(
        !fixture
            .manager
            .remove_execution_root(&mut NoHooks, RootRemoval::AtFinalization)
            .expect("attempt the removal"),
        "R18 is pruned by finalization *when empty*; a live worktree is not empty"
    );
    assert!(fixture.manager.execution_root().is_dir());

    fixture
        .manager
        .remove_worktree(&mut NoHooks, &slot)
        .expect("forced removal");
    fixture
        .manager
        .remove_intent(&mut NoHooks, &slot)
        .expect("intent removal");
    assert!(
        fixture
            .manager
            .remove_execution_root(&mut NoHooks, RootRemoval::AtFinalization)
            .expect("remove the root"),
        "an empty root is pruned"
    );
    assert!(!fixture.manager.execution_root().exists());
}

/// `FreshExecutionRoot`, PR12-INV7-PREPUBLICATION-EXECUTION-ROOT-ORPHAN: a fresh
/// run claims its root with one exclusive create of the leaf, inside the same
/// `Worktree.CreateExecutionRoot` funnel. The claim makes the root and its
/// scaffolding; a second claim of the same path is refused as unclaimed and
/// leaves it exactly as it was; and the idempotent form every other caller uses
/// still reuses it.
#[test]
fn a_fresh_execution_root_is_claimed_exclusively_and_a_claimed_one_is_never_claimed_twice() {
    let fixture = Fixture::new("fresh-root-claim");
    let root = fixture.manager.execution_root().to_path_buf();
    assert!(
        fs::symlink_metadata(&root).is_err(),
        "the premise: no root exists yet"
    );
    FreshExecutionRoot(&fixture.manager)
        .create_execution_root(&mut NoHooks)
        .expect("a fresh claim of an empty path");
    for directory in SCAFFOLDING {
        assert!(root.join(directory).is_dir(), "the claim makes {directory}");
    }

    let before = root_state(&root);
    match FreshExecutionRoot(&fixture.manager).create_execution_root(&mut NoHooks) {
        Err(FreshRootFailure::Unclaimed(UpstrokeError::Filesystem { path, source, .. })) => {
            assert_eq!(path, root, "the refusal names the root");
            assert_eq!(source.kind(), std::io::ErrorKind::AlreadyExists, "{source}");
        }
        other => panic!("a root already there is refused, not adopted: {other:?}"),
    }
    assert_eq!(
        root_state(&root),
        before,
        "the refused claim changed the root"
    );

    fixture
        .manager
        .create_execution_root(&mut NoHooks)
        .expect("the idempotent form still reuses the root");
}

/// The claim carried: a failure after the exclusive create — the after-phase
/// hook here, standing for a scaffolding directory or the durability barrier —
/// answers `Claimed`, so its caller knows the root, whole or in part, is its
/// own. A failure before it answers `Unclaimed` and leaves no root.
#[test]
fn a_failure_after_the_claim_leaves_the_root_claimed_and_one_before_it_leaves_none() {
    struct ErrorAt(HookPhase);

    impl EffectHooks for ErrorAt {
        fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
            if site == EffectSiteId::Worktree(WorktreeSite::CreateExecutionRoot) && phase == self.0
            {
                Injection::Error
            } else {
                Injection::Proceed
            }
        }

        fn refusal_cause(&self) -> Option<String> {
            None
        }
    }

    let fixture = Fixture::new("fresh-root-after");
    let root = fixture.manager.execution_root().to_path_buf();
    let failure = FreshExecutionRoot(&fixture.manager)
        .create_execution_root(&mut ErrorAt(HookPhase::After))
        .expect_err("the after phase fails");
    assert!(
        matches!(failure, FreshRootFailure::Claimed(_)),
        "made, then failed: {failure:?}"
    );
    for directory in SCAFFOLDING {
        assert!(
            root.join(directory).is_dir(),
            "the claimed root holds {directory}"
        );
    }

    let fixture = Fixture::new("fresh-root-before");
    let root = fixture.manager.execution_root().to_path_buf();
    let failure = FreshExecutionRoot(&fixture.manager)
        .create_execution_root(&mut ErrorAt(HookPhase::Before))
        .expect_err("the before phase fails");
    assert!(
        matches!(failure, FreshRootFailure::Unclaimed(_)),
        "nothing was made: {failure:?}"
    );
    assert!(fs::symlink_metadata(&root).is_err(), "and there is no root");
}

/// `PR28-REPLAY-FAILS-OPEN`. A misspelled site name is byte-for-byte
/// indistinguishable from "this site was deliberately left to measure", so a
/// parser that only looks for the site it wants cannot tell them apart. It
/// returned `None`, the run measured fresh, and an operator who asked to
/// replay a red run got a green one that replayed nothing.
///
/// Measured before the fix: `Object.CandidateStgae=44365` produced
/// `budget=39916us` with no `replayed` marker.
#[test]
fn a_replay_spec_naming_an_unknown_site_is_refused_rather_than_ignored() {
    let stage = EffectSiteId::Object(ObjectSite::CandidateStage);
    assert_eq!(
        parse_budget_spec("Object.CandidateStgae=44365", stage),
        Err(BudgetSpecError::UnknownSite(
            "Object.CandidateStgae".to_owned()
        )),
    );
    // The control that makes the assertion mean something: the *correctly*
    // spelled name is accepted, so the refusal is about the typo and not
    // about the parser rejecting everything.
    assert_eq!(
        parse_budget_spec("Object.CandidateStage=44365", stage),
        Ok(Some(std::time::Duration::from_micros(44365))),
    );
}

/// `PR28-REPLAY-FAILS-OPEN`, second shape. The old parser took the **first**
/// entry matching the site and then tried to parse it; a malformed first
/// entry produced `None` and a later valid duplicate was never reached.
///
/// Measured before the fix: `...=abc,...=44365` produced `budget=40971us`
/// with no `replayed` marker, while `...=44365,...=abc` replayed at 44365 —
/// so which entry won depended on order, which is reason enough to refuse
/// duplicates outright.
#[test]
fn a_duplicated_site_is_refused_rather_than_resolved_by_order() {
    let stage = EffectSiteId::Object(ObjectSite::CandidateStage);
    assert_eq!(
        parse_budget_spec(
            "Object.CandidateStage=abc,Object.CandidateStage=44365",
            stage
        ),
        Err(BudgetSpecError::NotAPositiveInteger(
            "Object.CandidateStage=abc".to_owned()
        )),
    );
    assert_eq!(
        parse_budget_spec("Object.CandidateStage=1,Object.CandidateStage=2", stage),
        Err(BudgetSpecError::Duplicate(
            "Object.CandidateStage".to_owned()
        )),
    );
}

/// `PR28-REPLAY-UNBOUNDED`. `u64::MAX` parsed happily. Measured before the
/// fix: the printed ladder's first rung asked for 2_049_638_230_412_172_119
/// microseconds — about **64,949 years** — and `kill_git_child` waits out
/// its rung unconditionally, so the run would have ended at CI's job timeout
/// rather than at any assertion.
#[test]
fn a_replay_budget_past_the_ceiling_is_refused() {
    let stage = EffectSiteId::Object(ObjectSite::CandidateStage);
    assert_eq!(
        parse_budget_spec("Object.CandidateStage=18446744073709551615", stage),
        Err(BudgetSpecError::AboveCeiling {
            site: "Object.CandidateStage".to_owned(),
            micros: u64::MAX,
        }),
    );
    // The boundary itself is allowed, so the ceiling is a limit and not an
    // off-by-one that silently narrows what a replay may ask for.
    assert_eq!(
        parse_budget_spec(
            &format!("Object.CandidateStage={MAX_REPLAY_BUDGET_US}"),
            stage
        ),
        Ok(Some(std::time::Duration::from_micros(MAX_REPLAY_BUDGET_US))),
    );
}

/// The legitimate partial replay this must not break: pin some sites, leave
/// the rest to measure. Witnessed by hand while building the feature — two
/// sites replayed and two measured in the same run — and pinned here so the
/// validation added above cannot quietly turn "unmentioned" into an error.
#[test]
fn a_spec_that_omits_a_site_leaves_that_site_to_be_measured() {
    assert_eq!(
        parse_budget_spec(
            "Object.CandidateStage=44365",
            EffectSiteId::Object(ObjectSite::ProposalCherryPick)
        ),
        Ok(None),
    );
    assert_eq!(
        parse_budget_spec("", EffectSiteId::Object(ObjectSite::CandidateStage)),
        Ok(None),
    );
}

/// A malformed entry is refused even when it names no site this run asks
/// about, because the operator's intent was to replay and half a spec cannot
/// deliver it.
#[test]
fn a_malformed_entry_is_refused_even_for_a_site_this_run_does_not_want() {
    assert_eq!(
        parse_budget_spec(
            "Object.ProposalCherryPick",
            EffectSiteId::Object(ObjectSite::CandidateStage)
        ),
        Err(BudgetSpecError::Malformed(
            "Object.ProposalCherryPick".to_owned()
        )),
    );
}

/// The partition itself, over **every** real site rather than one example.
///
/// An earlier version of this test named `Object.CandidateCommitTree` alone,
/// which asserted an instance and not the property: replacing the
/// `SAMPLED_SITES` membership check with `named == CandidateCommitTree`
/// special-cased that one site, left every other unsampled site failing open,
/// and the whole suite stayed green. Measured.
#[test]
fn every_real_site_is_either_replayable_or_refused_as_unsampled() {
    let all = EffectSiteId::all();
    assert!(
        all.len() > SAMPLED_SITES.len(),
        "there must be unsampled sites, or this test asserts nothing"
    );
    for site in all {
        let spec = format!("{}=1000", site.name());
        let got = parse_budget_spec(&spec, site);
        if SAMPLED_SITES.contains(&site) {
            assert_eq!(
                got,
                Ok(Some(std::time::Duration::from_micros(1000))),
                "{} is sampled and must be replayable",
                site.name()
            );
        } else {
            assert_eq!(
                got,
                Err(BudgetSpecError::NotSampled(site.name().to_owned())),
                "{} is a real site this sampler never drives, so naming it must \
                     refuse rather than fall through to a fresh measurement",
                site.name()
            );
        }
    }
}

/// `SAMPLED_SITES` and the command table are two statements of one fact.
/// Nothing but this test makes them agree: adding an arm to `sampled_command`
/// without adding the site here would leave the new arm unreachable through a
/// replay and unobserved by any other test.
#[test]
fn the_replayable_site_list_matches_the_commands_that_exist() {
    let fixture = Fixture::created("site-list-agreement");
    let slot = fixture.task("agree", 0);
    for site in EffectSiteId::all() {
        let has_command = has_sampling_command(site, &fixture, &slot);
        assert_eq!(
            has_command,
            SAMPLED_SITES.contains(&site),
            "{} has a sampling command but is not in SAMPLED_SITES (or the reverse); \
                 the two lists have drifted",
            site.name()
        );
    }
}

/// **Every** refusal must reach the operator through the environment edge,
/// not merely the one an earlier test happened to use.
///
/// With only `UnknownSite` covered, `Err(BudgetSpecError::NotSampled(_)) => None`
/// survived: the direct parser test still saw `NotSampled`, the edge test still
/// panicked for its typo, and a real-but-unsampled spec fell through to four
/// fresh measurements. Asserting the variant name appears also pins the
/// `{error:?}` in the message, whose removal would hide the distinction the
/// two errors exist to draw.
#[test]
fn every_refusal_reaches_the_operator_through_the_environment_edge() {
    let stage = EffectSiteId::Object(ObjectSite::CandidateStage);
    for (spec, variant) in [
        ("Object.CandidateStgae=1", "UnknownSite"),
        ("Object.CandidateCommitTree=1", "NotSampled"),
        ("Object.CandidateStage", "Malformed"),
        ("Object.CandidateStage=abc", "NotAPositiveInteger"),
        ("Object.CandidateStage=99999999", "AboveCeiling"),
        (
            "Object.CandidateStage=1,Object.CandidateStage=2",
            "Duplicate",
        ),
    ] {
        let message = panic_message(|| {
            let _unused: Option<std::time::Duration> = budget_from_var(Ok(spec.to_owned()), stage);
        })
        .unwrap_or_else(|| panic!("`{spec}` must be refused at the edge, not silently measured"));
        assert!(
            message.contains(variant),
            "the refusal for `{spec}` must name {variant} so the operator can tell \
                 the refusals apart; got: {message}"
        );
    }
}

/// The repair's own blind spot. Validating against the whole `EffectSiteId`
/// registry accepted any *real* site, including the many this sampler never
/// drives — so `Object.CandidateCommitTree` parsed, matched none of the four
/// sampled sites, and every one of them fell through to a fresh measurement
/// while the run reported success.
///
/// Measured on the unfixed repair: zero `replayed` markers, four fresh
/// budgets, `test result: ok`. No mutation was needed to expose it.
#[test]
fn a_real_site_this_sampler_never_drives_is_refused() {
    let stage = EffectSiteId::Object(ObjectSite::CandidateStage);
    assert_eq!(
        parse_budget_spec("Object.CandidateCommitTree=44365", stage),
        Err(BudgetSpecError::NotSampled(
            "Object.CandidateCommitTree".to_owned()
        )),
    );
    // Every site the sampler *does* drive is still accepted, so the new check
    // narrows the domain to exactly the replayable set and no further.
    for site in SAMPLED_SITES {
        assert_eq!(
            parse_budget_spec(&format!("{}=1000", site.name()), site),
            Ok(Some(std::time::Duration::from_micros(1000))),
            "{} is sampled and must be replayable",
            site.name()
        );
    }
}

/// `std::env::var` reports `NotPresent` and `NotUnicode` as different errors.
/// Collapsing them made a spec that was set but not valid UTF-8 look exactly
/// like no spec at all — every site measuring fresh, against the adjacent
/// promise that an unhonourable spec is refused.
///
/// This tests the environment *edge* rather than the parser. All the other
/// replay tests call `parse_budget_spec` directly, so before this existed the
/// panic arm could be replaced with `Err(_) => None` and the whole suite
/// stayed green.
#[test]
fn an_absent_variable_is_absence_and_a_present_one_is_not() {
    let stage = EffectSiteId::Object(ObjectSite::CandidateStage);
    assert_eq!(
        budget_from_var(Err(std::env::VarError::NotPresent), stage),
        None,
        "no spec means measure, which is the ordinary case"
    );
    assert_eq!(
        budget_from_var(Ok("Object.CandidateStage=44365".to_owned()), stage),
        Some(std::time::Duration::from_micros(44365)),
    );
}

/// The edge must refuse a spec the parser rejects, not just an unreadable
/// variable. Without this, replacing the parse-error arm with
/// `Err(_) => None` leaves every other replay test green: they all call
/// `parse_budget_spec` directly and never exercise what the edge does with
/// its answer.
#[test]
#[should_panic(expected = "not a spec this run can honour")]
fn a_spec_the_parser_rejects_is_refused_at_the_environment_edge() {
    let _ = budget_from_var(
        Ok("Object.CandidateStgae=44365".to_owned()),
        EffectSiteId::Object(ObjectSite::CandidateStage),
    );
}

/// The other half of the edge: a value that is present but unusable must not
/// be mistaken for absence.
#[test]
#[should_panic(expected = "not valid UTF-8")]
fn a_present_but_non_unicode_variable_is_refused_not_treated_as_unset() {
    let invalid = {
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStringExt as _;
            std::ffi::OsString::from_vec(vec![0x66, 0x6f, 0x80, 0x6f])
        }
        #[cfg(not(unix))]
        {
            use std::os::windows::ffi::OsStringExt as _;
            std::ffi::OsString::from_wide(&[0x66, 0x6f, 0xD800, 0x6f])
        }
    };
    let _ = budget_from_var(
        Err(std::env::VarError::NotUnicode(invalid)),
        EffectSiteId::Object(ObjectSite::CandidateStage),
    );
}

/// The Unix arm makes exactly one attempt per removal, and the seam reports
/// each.
///
/// The seam exists for `a_worktree_whose_killed_child_is_still_closing_is_removed_not_refused`
/// in `tests.rs` (the Windows control), which is the only place a
/// retry can happen — so on every other leg it would be code nothing exercises,
/// and a mis-wiring of it would show up only on the platform whose suite is
/// hardest to run. This pins it where CI runs it every time.
///
/// Two removals, one attempt each, not "at least one": since #329 the forced
/// removal deletes the registration it bound directly instead of pruning
/// (`48f2af7a:reviews/2026-10-01-pr11-follow-up-b-record.md`, §2.5), so
/// `remove_tree_once_handles_close` is called once for the checkout and once for
/// the Git admin directory, and each call's one attempt is numbered 1. The seam
/// reports the most attempts one removal made, so a count above one, or an
/// observer run more than twice, would mean it is counting something other
/// than what it says.
///
/// **What this deliberately does not claim.** An earlier version said it proved
/// the observer runs "once per attempt rather than once per call". It cannot: a
/// Unix removal has exactly one attempt, so one call and one attempt are the
/// same number and no assertion here can separate them. That property is only
/// observable where a retry is, and the Windows control observes it directly by
/// requiring a count above its derived floor. The claim was removed rather than
/// dressed up, which is the `SOL-8D4-04` repair.
#[cfg(not(windows))]
#[test]
fn a_removal_records_the_one_attempt_the_unix_arm_makes() {
    use std::sync::atomic::{AtomicU32, Ordering};

    let fixture = Fixture::created("attempt-seam");
    let slot = fixture.task("alpha", 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &slot)
        .expect("the intent must be durable");
    fixture
        .manager
        .add_worktree(&mut NoHooks, &slot, &fixture.head)
        .expect("the worktree to remove");

    let calls = Arc::new(AtomicU32::new(0));
    let ordinals = Arc::new(AtomicU32::new(0));
    let counted = Arc::clone(&calls);
    let seen = Arc::clone(&ordinals);
    let observing = super::fixture::observe_removal_attempts(Box::new(move |attempt| {
        counted.fetch_add(1, Ordering::SeqCst);
        seen.fetch_max(attempt, Ordering::SeqCst);
    }));

    fixture
        .manager
        .remove_worktree(&mut NoHooks, &slot)
        .expect("an unheld worktree is removed on the first attempt");

    assert_eq!(
        observing.count(),
        1,
        "each removal, the checkout's and its registration's, made one attempt, and the seam \
         must say so"
    );
    assert_eq!(
        calls.load(Ordering::SeqCst),
        2,
        "the observer ran once for each of those two attempts"
    );
    assert_eq!(
        ordinals.load(Ordering::SeqCst),
        1,
        "each attempt is numbered from one, which is what the retry assertions read"
    );
}

/// The observation is this thread's, and the guard's drop ends it.
///
/// Both halves matter to the Windows control
/// `a_worktree_whose_killed_child_is_still_closing_is_removed_not_refused` in
/// `tests.rs`. The suite runs at
/// `--test-threads=16` and several of its tests remove worktrees, so a
/// process-wide counter would report a neighbour's removals as this test's; and
/// a guard that left its observer installed would hand the closure to whatever
/// ran next on the same thread, which for a test that unwinds is a closure
/// holding channels nobody is reading.
///
/// **The second half is asserted through the observer rather than the counter**,
/// and that is the `SOL-8D4-04` repair. Reading `count()` after the drop proves
/// nothing about the drop: the next observation resets the counter to zero on
/// the way in, so the assertion passed whether or not the guard had uninstalled
/// anything, and deleting `AttemptObservation`'s `Drop` left the test green. A
/// counting observer that outlives its guard is a different matter — if the
/// uninstall does not happen, the removal below reaches it and the count moves.
#[cfg(not(windows))]
#[test]
fn the_attempt_observation_is_this_threads_and_ends_with_its_guard() {
    use std::sync::atomic::{AtomicU32, Ordering};

    let fixture = Fixture::created("attempt-seam-scope");
    let slot = fixture.task("alpha", 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &slot)
        .expect("the intent must be durable");
    fixture
        .manager
        .add_worktree(&mut NoHooks, &slot, &fixture.head)
        .expect("the worktree to remove");

    // Counting, not a no-op: this is the only thing that can still be observed
    // once the guard is gone, so it is what the second assertion reads.
    let reached = Arc::new(AtomicU32::new(0));
    let counted = Arc::clone(&reached);
    let observing = super::fixture::observe_removal_attempts(Box::new(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
    }));

    // A removal on ANOTHER thread must not reach this observation. The second
    // fixture is that thread's own, because two removals of one slot are a
    // different test.
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let other = Fixture::created("attempt-seam-elsewhere");
            let slot = other.task("beta", 1);
            other
                .manager
                .write_intent(&mut NoHooks, &slot)
                .expect("the intent must be durable");
            other
                .manager
                .add_worktree(&mut NoHooks, &slot, &other.head)
                .expect("the worktree to remove");
            other
                .manager
                .remove_worktree(&mut NoHooks, &slot)
                .expect("removed on its own thread");
        });
    });
    assert_eq!(
        observing.count(),
        0,
        "another thread's removal is not this observation's attempt"
    );
    assert_eq!(
        reached.load(Ordering::SeqCst),
        0,
        "and it does not reach this thread's observer either"
    );

    drop(observing);
    // With the guard gone the observer must be uninstalled, so this removal --
    // on this very thread, where it would otherwise be seen -- reaches nothing.
    fixture
        .manager
        .remove_worktree(&mut NoHooks, &slot)
        .expect("an unheld worktree is removed");
    assert_eq!(
        reached.load(Ordering::SeqCst),
        0,
        "the guard's drop must uninstall the observer: a removal after it reached the closure, \
         so the observation outlived the guard that owns it"
    );
}

/// The walk's own guarantee, driven directly: a root that is not plain
/// components below the anchor — `..` in the remainder, or no common prefix
/// at all — is refused rather than walked. The walk answered "no reparse
/// point" for such a root, true of a chain it never inspected, and on Linux
/// `derive` then succeeded with `<private>/workspaces/<key>/../../../escape`
/// as its execution root. Through `derive` these shapes are now refused
/// earlier, as run ids; this pins the arm behind that one.
#[test]
fn an_execution_root_with_no_plain_chain_below_the_private_root_refuses_before_any_effect() {
    let fixture = Fixture::new("root-not-below");
    let anchor = fixture.manager.private_root().to_path_buf();
    for root in [
        anchor
            .join("workspaces")
            .join("k")
            .join("..")
            .join("..")
            .join("..")
            .join("escape"),
        fixture.root.join("escape"),
    ] {
        let error = refuse_reparse_points(&anchor, &root, Leaf::Directory)
            .expect_err("a root with no plain chain below the anchor refuses");
        let message = refusal_of(&error);
        assert!(
            message.contains("does not lie below the authorized private root"),
            "{}: the refusal must name its reason: {message}",
            root.display()
        );
    }
    assert!(
        !fixture.root.join("escape").exists() && !anchor.join("workspaces").exists(),
        "and perform no effect"
    );
}

/// A run id is one plain component, refused at `derive` before any path is
/// built. `Path::join` lets an absolute id replace the whole prefix, so an
/// absolute id naming a peer run's root aliased that root: `revalidate`
/// treated the peer's worktree as this manager's slot and `remove_worktree`
/// could have deleted its checkout and Git admin entry. `.` passed the walk
/// because `components()` folds a non-leading `.` away, aliasing the repo-key
/// directory. Every shape, on every platform.
#[test]
fn a_run_id_that_is_not_one_plain_component_is_refused_before_any_path_is_built() {
    let victim = Fixture::created("alias-victim");
    let slot = victim.add_task(&mut NoHooks, "k1", 1);
    let victim_root = victim
        .manager
        .execution_root()
        .to_str()
        .expect("a UTF-8 scratch path")
        .to_owned();
    for run_id in [
        victim_root.as_str(),
        ".",
        "..",
        "",
        "../../../escape",
        "/escape",
        "a/b",
        "-run",
        "run.",
    ] {
        let error = WorkspaceManager::derive(&victim.base, &victim.private, run_id, "inc-2")
            .expect_err("a run id that is not one plain component refuses");
        let message = refusal_of(&error);
        assert!(
            message.contains("refusing the run id"),
            "{run_id:?}: the refusal must name its reason: {message}"
        );
    }
    assert!(
        victim.manager.slot_path(&slot).is_dir(),
        "and the peer's worktree is untouched"
    );
    assert!(
        !victim.root.join("escape").exists(),
        "and nothing was built"
    );
}

/// An absent managed base, or an absent private root, is "not a real
/// directory" — the refusal `execution_root` names — and not an I/O failure
/// to read it. Only an actual not-found becomes absence; a leaf that cannot
/// be read for any other reason stays an error.
#[test]
fn an_absent_managed_base_or_private_root_refuses_as_not_a_real_directory() {
    let fixture = Fixture::new("absent-leaf");
    let absent = fixture.root.join("absent");
    for (site, base, private) in [
        ("derive/base", absent.as_path(), fixture.private.as_path()),
        (
            "derive/private-root",
            fixture.base.as_path(),
            absent.as_path(),
        ),
    ] {
        let error = WorkspaceManager::derive(base, private, "01KZSWEEP00000000000000009", "inc-1")
            .expect_err("an absent leaf refuses");
        let message = refusal_of(&error);
        assert!(
            message.contains("not a real directory"),
            "{site}: the refusal must name its reason: {message}"
        );
        assert!(
            message.contains(&absent.display().to_string()),
            "{site}: and the path: {message}"
        );
    }
}

/// A `..` below a component that does not exist has no directory to refer
/// to. POSIX cannot traverse the absent directory, so the peel meets the
/// `..`, finds no plain component left to peel, and returns that failure
/// naming the prefix it stopped at — rather than the raw path, whose lexical
/// `starts_with` would have answered "inside" for a path the filesystem
/// never resolved. Evaluated on the Unix legs; Win32 resolves the same shape
/// before the filesystem sees it, and the test below pins that answer.
#[cfg(unix)]
#[test]
fn a_dot_dot_below_an_absent_component_is_refused_rather_than_compared_lexically() {
    let tree = acquire(&std::env::temp_dir(), "canonical-dotdot").expect("acquire a scratch tree");
    let real = tree.path().canonicalize().expect("canonical scratch");
    let path = real.join("missing").join("..").join("x");
    let error = canonical_prefix(&path).expect_err("no canonical form exists");
    let stopped_at = real.join("missing").join("..");
    assert!(
        matches!(
            &error,
            UpstrokeError::Io { path, source }
                if path == &stopped_at && source.kind() == std::io::ErrorKind::NotFound
        ),
        "the error names the prefix the peel stopped at: {error}"
    );
}

/// A relative path is anchored at the current directory, so `missing` and
/// `./missing` resolve alike. The peel used to stop at the empty parent and
/// report the first component as a failed prefix, while the same path spelt
/// `./missing` peeled to `.` and resolved — two answers for one path, and a
/// public caller (`quiescence`) failed as I/O on one spelling and reached its
/// ordinary verdict on the other.
#[test]
fn canonical_prefix_anchors_a_relative_path_at_the_current_directory() {
    let first = PathBuf::from(format!("upstroke-absent-{}", std::process::id()));
    let cwd = strip_verbatim(
        std::env::current_dir()
            .expect("current directory")
            .canonicalize()
            .expect("canonical current directory"),
    );
    let expected = cwd.join(&first).join("x");
    assert_eq!(
        canonical_prefix(&first.join("x")).expect("anchored at the current directory"),
        expected
    );
    assert_eq!(
        canonical_prefix(&Path::new(".").join(&first).join("x"))
            .expect("the same path spelt with `.`"),
        expected
    );
}

/// A relative path whose first component exists and whose next does not:
/// the peel finds the existing prefix under the current directory and
/// rejoins the rest, exactly as it does for an absolute path. `src/` exists
/// at the crate root, which is where the suite runs.
#[test]
fn canonical_prefix_resolves_an_existing_relative_prefix_and_rejoins_the_rest() {
    let cwd = strip_verbatim(
        std::env::current_dir()
            .expect("current directory")
            .canonicalize()
            .expect("canonical current directory"),
    );
    let absent = format!("upstroke-absent-{}", std::process::id());
    let path = Path::new("src").join(&absent).join("x");
    assert_eq!(
        canonical_prefix(&path).expect("an existing relative prefix resolves"),
        cwd.join("src").join(&absent).join("x")
    );
}

/// An anchor that names nothing is the same refusal as one that is a file
/// or a link — at the anchor's own check, and at its canonical pin should it
/// vanish between the two, which routes absence through the same predicate.
/// That race cannot be staged from a test; the arm is decided by the rule
/// this drives at the function's edge.
#[test]
fn an_absent_anchor_refuses_as_not_a_real_directory() {
    let fixture = Fixture::new("absent-anchor");
    let anchor = fixture.root.join("never-created");
    let error = refuse_reparse_points(&anchor, &anchor.join("workspaces"), Leaf::Directory)
        .expect_err("an absent anchor refuses");
    let message = refusal_of(&error);
    assert!(
        message.contains("not a real directory"),
        "the refusal must name its reason: {message}"
    );
}

/// A run id is the canonical ULID `DESIGN.md` §15 specifies, as this crate's
/// generator spells it, and nothing else by shape: a lowercase or mixed-case
/// spelling names the same root as its uppercase twin on a case-insensitive
/// filesystem, so two managers of one root cannot be derived through a case
/// variant, and the "manager's own slot" classification cannot be reached
/// through a non-canonical id at all.
#[test]
fn a_run_id_is_the_canonical_ulid_and_a_case_variant_is_refused() {
    let fixture = Fixture::new("run-id-canonical");
    let generated = crate::ulid::ulid();
    WorkspaceManager::derive(&fixture.base, &fixture.private, &generated, "inc-1")
        .expect("a generated id is the canonical spelling");
    let lowered = generated.to_ascii_lowercase();
    let mixed: String = generated
        .chars()
        .enumerate()
        .map(|(i, c)| {
            if i % 2 == 0 {
                c.to_ascii_lowercase()
            } else {
                c
            }
        })
        .collect();
    for run_id in [
        "run1",
        "RUN1",
        lowered.as_str(),
        mixed.as_str(),
        "8ZZZZZZZZZZZZZZZZZZZZZZZZZ",
    ] {
        let error = WorkspaceManager::derive(&fixture.base, &fixture.private, run_id, "inc-1")
            .expect_err("a non-canonical run id refuses");
        let message = refusal_of(&error);
        assert!(
            message.contains("refusing the run id"),
            "{run_id:?}: the refusal must name its reason: {message}"
        );
    }
    assert!(
        !fixture.private.join("workspaces").exists(),
        "and nothing was built for any of them"
    );
}

/// The Windows half of the test above: Win32 resolves `..` lexically before
/// the filesystem sees it, so `missing\..` canonicalizes to the scratch
/// directory and the peel rejoins `x` onto it. Evaluated on the Windows legs.
#[cfg(windows)]
#[test]
fn windows_resolves_a_dot_dot_below_an_absent_component_before_the_filesystem_sees_it() {
    let tree = acquire(&std::env::temp_dir(), "canonical-dotdot").expect("acquire a scratch tree");
    let real = strip_verbatim(tree.path().canonicalize().expect("canonical scratch"));
    let path = real.join("missing").join("..").join("x");
    assert_eq!(
        canonical_prefix(&path).expect("Win32 resolves the `..`"),
        real.join("x")
    );
}
