use super::*;

// ---------------------------------------------------------------------------
// The scratch guard itself
//
// Everything above owns a run-directory tree for the length of one test. These
// measure that ownership: that a root is taken rather than found, that a
// creation which fails part-way still leaves a guard over what it did create,
// that both exits reclaim, that a reclaim which fails is reported on the normal
// path and suppressed on the unwinding one, and that an absence claim is proof
// rather than a stat that declined to answer.
// ---------------------------------------------------------------------------

/// The payload of a caught panic, as a string.
fn panic_message(payload: &Box<dyn std::any::Any + Send>) -> String {
    payload
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| payload.downcast_ref::<&str>().copied())
        .unwrap_or_default()
        .to_owned()
}

/// Two acquisitions under one tag get two roots, and neither touches the other.
///
/// The hazard this closes is the whole of `PR64-OWNERSHIP-001`. The replaced
/// helper named its root `upstroke-emit-<tag>-<pid>-<n>` in the shared temp
/// directory, so two holders — two processes, or one process whose pid was
/// recycled — collided on a path; a fixture that resolved the collision by
/// removing what it found deleted a tree it had no claim on.
///
/// Both halves are measured. **Distinct roots**: a cached root fails
/// `assert_ne!`; two draws in one process differ by nonce, which is
/// distinctness and not unpredictability (PR #149). **Nothing pre-cleaned**: the first tree
/// is still live and still populated when the second acquisition runs, so a
/// removal that made room for the second would take the first's run directories
/// with it, and every later assertion here would fail.
///
/// The removal half has a second, stronger control that is not a test at all: a
/// `TOPOLOGY_MODULE` may name no raw `fs` mutation, so `fs::remove_dir_all` in
/// this file is a clippy `disallowed_methods` denial under `-D warnings` — a
/// build failure, not a red test.
#[test]
fn two_scratches_with_one_tag_get_distinct_roots_and_neither_precleans_the_other() {
    let first = Scratch::acquire("one-tag");
    assert!(
        confirmed_present(&first.public) && confirmed_present(&first.private),
        "the first tree's run directories"
    );

    // BOTH LIVE AT ONCE. The first guard still holds its root while the second
    // acquisition runs, so a name that did not vary would be refused here.
    let second = Scratch::acquire("one-tag");

    assert_ne!(
        first.root(),
        second.root(),
        "one tag produced one root twice; colliding on a path another holder is \
         using is the hazard the token exists for"
    );
    assert!(
        confirmed_present(&first.public) && confirmed_present(&first.private),
        "the second acquisition reclaimed the first holder's tree to make room"
    );
    assert!(
        confirmed_present(&second.public) && confirmed_present(&second.private),
        "the second tree's run directories"
    );

    let (first_root, second_root) = (first.root().to_path_buf(), second.root().to_path_buf());
    drop(first);
    assert!(
        confirmed_absent(&first_root),
        "the first holder's tree survived its only holder"
    );
    assert!(
        confirmed_present(&second.public),
        "reclaiming one tree took a sibling's with it"
    );
    drop(second);
    assert!(
        confirmed_absent(&second_root),
        "the second holder's tree survived its only holder"
    );
}

/// A creation that fails part-way still leaves a guard over what it created.
///
/// `PR64-CONSTRUCT-002`. `RunPaths::create_hooked` creates the public half at
/// `RunDir.CreatePublicDir` and the private half at `RunDir.CreatePrivateDir`,
/// so a refusal at the second returns `Err` with the first already on disk. A
/// guard built from that call's return value never exists on this path, and the
/// public half is left in the shared temp directory with nothing owning it.
///
/// The assertions run in the order the defect needs: the public half **is**
/// there (so the creation really did get past P0 and the witness is not
/// vacuous), the private half is **provably** absent, and after the guard drops
/// the whole tree is gone.
#[test]
fn a_creation_that_fails_part_way_still_leaves_a_reclaiming_guard() {
    let mut refusing = RefuseSite(EffectSiteId::RunDir(RunDirSite::CreatePrivateDir));
    let (scratch, created) = Scratch::acquire_hooked("partial-creation", &mut refusing);

    let error = created.expect_err("the private half was refused at `Before`");
    assert!(
        confirmed_present(&scratch.public),
        "the refusal came before the public half was created, so this witness \
         would pass over a creation that never started: {error}"
    );
    assert!(
        confirmed_absent(&scratch.private),
        "the site refused at `Before`, so its primitive must not have run"
    );

    let root = scratch.root().to_path_buf();
    drop(scratch);
    assert!(
        confirmed_absent(&root),
        "a creation that failed part-way leaked its public half: {error}"
    );
}

/// The guard reclaims on an unwind as well as on a normal return.
///
/// A fixture that reclaimed at the end of its body leaks its tree on exactly
/// the runs that matter — the failing ones — and a suite that leaks a directory
/// per failing fixture is how a build box exhausts its inodes while `df` still
/// reports free space.
#[test]
fn a_guard_reclaims_on_an_unwind_as_well_as_on_a_normal_return() {
    let scratch = Scratch::acquire("normal-return");
    let returned = scratch.root().to_path_buf();
    assert!(
        confirmed_present(&returned),
        "the tree is there to begin with"
    );
    drop(scratch);
    assert!(
        confirmed_absent(&returned),
        "a normal return left its tree behind"
    );

    let scratch = Scratch::acquire("unwound");
    let unwound = scratch.root().to_path_buf();
    assert!(
        confirmed_present(&unwound),
        "the tree is there to begin with"
    );
    let outcome = std::panic::catch_unwind(AssertUnwindSafe(move || {
        let _held_across_the_panic = scratch;
        panic!("a fixture failing the way a failing fixture fails");
    }));
    assert!(
        outcome.is_err(),
        "the closure panics, or nothing was measured"
    );
    assert!(
        confirmed_absent(&unwound),
        "a tree survived the unwind that dropped its guard"
    );
}

/// A reclaim that did not happen is **raised** when the drop is a normal one.
///
/// `let _ =` on the reclaim's outcome reads exactly like this on the path below
/// — and makes a leaked tree silent on every path, this one included. So the
/// outcome is matched, and the message names the tree, because a panic that
/// does not say which tree leaked is not a diagnosis.
///
/// **No assertion runs while a tree is unowned.** The witness is in three
/// phases and the order is the whole safety argument: *measure* everything
/// while the refused tree is still on disk, taking no assertion at all;
/// *recover* the token slice 1 handed back and re-arm a guard over it, then
/// release that guard and the outer one so nothing is left to leak; and only
/// then *assert*, at a point where a failing assertion unwinds past nothing.
/// The previous shape asserted with a live fallback and an `expect` ahead of
/// it, which left two windows where a red assertion cost a directory.
#[test]
fn a_reclaim_failure_on_the_normal_path_is_reported() {
    // ---- measure ---------------------------------------------------------
    let outer = acquire(&std::env::temp_dir(), "reported-outer").expect("the outer tree");
    let scratch = Scratch::acquire_refusing_reclaim(outer.path(), "reported");
    let root = scratch.root().to_path_buf();
    let parked = scratch.parked();

    let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| drop(scratch)));
    let (returned, reported) = {
        let mut parked = parked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (parked.token.take(), parked.reported.take())
    };
    // The control for every claim below: a refusal that had removed the tree
    // anyway would pass the message assertions and measure nothing.
    let survived = confirmed_present(&root);

    // ---- recover, then release -------------------------------------------
    let fallback = returned.map(ScratchTree::rearm);
    let recovered = fallback.is_some();
    drop(fallback);
    let reclaimed = confirmed_absent(&root);
    drop(outer);

    // ---- assert, owning nothing ------------------------------------------
    assert!(
        recovered,
        "a refused reclaim must hand its token back for somebody to own the tree with"
    );
    assert!(
        survived,
        "the refusing remover removed the tree anyway, so nothing here was measured"
    );
    let message =
        panic_message(&outcome.expect_err("a reclaim that did not happen must not return quietly"));
    assert!(
        message.contains("was not reclaimed"),
        "the panic must say what happened: {message:?}"
    );
    assert!(
        message.contains(&root.display().to_string()),
        "the panic must name the tree that leaked: {message:?}"
    );
    assert_eq!(
        reported,
        Some(Report::Raised(message.clone())),
        "on the normal path the report IS the panic, and the record must say so"
    );
    assert!(reclaimed, "the re-armed fallback did not reclaim the tree");
}

/// The same failure, while the thread is **already unwinding**, is suppressed.
///
/// A panic raised from a `Drop` that runs during an unwind aborts the process.
/// That abort would replace the report of whatever actually failed with nothing
/// at all, so this arm parks its record and does not raise — and the payload
/// that comes back out must still be the closure's own, not the reclaim's.
///
/// Removing the `std::thread::panicking()` guard turns this test into a
/// `SIGABRT`, which is a kill rather than a red assertion; that is the shape of
/// the mutation and the reason the guard is there. Because an abort ends the
/// process, that mutant is run against this test **alone**, and the rest of the
/// file is run under the same mutant separately — an abort attributes to
/// nothing if every other result died with it.
///
/// Same three phases as its sibling, and for the same reason: measure while the
/// tree is still there, recover the token and release every guard, then assert
/// owning nothing.
#[test]
fn a_reclaim_failure_while_already_unwinding_is_suppressed() {
    /// The failure under test — the one whose diagnosis an abort would destroy.
    const UNDER_TEST: &str = "the failure this unwind is carrying";

    let outer = acquire(&std::env::temp_dir(), "suppressed-outer").expect("the outer tree");
    let scratch = Scratch::acquire_refusing_reclaim(outer.path(), "suppressed");
    let root = scratch.root().to_path_buf();
    let parked = scratch.parked();

    let outcome = std::panic::catch_unwind(AssertUnwindSafe(move || {
        let _dropped_while_unwinding = scratch;
        panic!("{UNDER_TEST}");
    }));

    let (returned, reported) = {
        let mut parked = parked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (parked.token.take(), parked.reported.take())
    };
    let survived = confirmed_present(&root);

    // ---- recover, then release -------------------------------------------
    let fallback = returned.map(ScratchTree::rearm);
    let recovered = fallback.is_some();
    drop(fallback);
    let reclaimed = confirmed_absent(&root);
    drop(outer);

    // ---- assert, owning nothing ------------------------------------------
    assert!(
        recovered,
        "a refused reclaim must hand its token back for somebody to own the tree with"
    );
    assert!(
        survived,
        "the refusing remover removed the tree anyway, so nothing here was measured"
    );
    let message = panic_message(&outcome.expect_err("the closure panics"));
    assert_eq!(
        message, UNDER_TEST,
        "the suppressed arm replaced the failure under test with its own"
    );
    // Suppressed is not swallowed. This arm may not raise, so it hands the
    // line to the scratch subsystem's reporter instead — and the record says
    // which arm ran and whether the write landed. The record is the arm's own
    // account of itself; that the line truly crosses stderr is asserted from
    // outside the process, by `rundir::scratch_tree`'s delivery witnesses
    // (`PR78-EMIT-UNWIND-REPORT-ORACLE`).
    let Some(Report::Reported { message, delivered }) = reported else {
        panic!("the unwinding arm must report through the subsystem: {reported:?}");
    };
    assert!(
        delivered,
        "the reporter refused a live stderr, so the suppression path was not measured"
    );
    assert!(
        message.contains("was not reclaimed") && message.contains(&root.display().to_string()),
        "the report must name the tree and what happened: {message:?}"
    );
    assert!(reclaimed, "the re-armed fallback did not reclaim the tree");
}

/// An **ordinary** fixture's unwinding reclaim failure still reports, with
/// nobody holding its slot.
///
/// `PR78-EMIT-UNWIND-REPORT-LOST`. The suppressed arm used to put its line in
/// the fixture's own [`ParkedSlot`] and nowhere else. Every `Scratch` owns that
/// slot, and an ordinary fixture is the only thing holding it — so the slot died
/// with the owner and the leak was silent. It read as covered because the two
/// injected witnesses clone the slot out first, which is precisely the shape no
/// real fixture has.
///
/// So this witness takes **no** `parked()` clone. What is left is the channel
/// every fixture actually has: [`report_reclaim_failure`], the scratch
/// subsystem's own fallible reporter. Three things are measured — the process
/// did not abort, the payload that comes back is still the closure's own, and
/// the refused tree really was left on disk for the outer guard to take.
///
/// That the line reaches **stderr** is not assertable from here: redirecting
/// fd 2 needs `unsafe`, and a subprocess needs `Command`, which a
/// `TOPOLOGY_MODULE` may not name. Nor is it assertable from any branch of
/// this file — the `Report::Reported { delivered }` record is written by the
/// same arm whose behaviour is in question, so a reporter rewritten to format
/// the line and return `Ok(())` without writing certifies itself and stays
/// green (`PR78-EMIT-UNWIND-REPORT-ORACLE`). Delivery is therefore asserted
/// from **outside the process**, by the reporter's own module:
/// `rundir::scratch_tree`'s witness
/// `an_unobserved_unwind_report_reaches_the_process_stderr` spawns exactly
/// this test as a child of the test binary and reads the report off the
/// child's actual fd 2 — with a silence control over a succeeding reclaim,
/// and a full-stderr control (Linux-gated, `/dev/full`) that fails the real
/// write and holds this same arm to its suppression.
///
/// The outer tree is what reclaims here, and it has to be: the token comes back
/// into a slot nobody is watching, which is the ordinary fixture's situation and
/// the whole subject of the finding.
#[test]
fn an_unwinding_reclaim_failure_reports_with_no_observer_on_the_slot() {
    /// The failure under test — the one an abort would erase.
    const UNDER_TEST: &str = "the failure an unobserved fixture is carrying";

    let outer = acquire(&std::env::temp_dir(), "unobserved-outer").expect("the outer tree");
    let scratch = Scratch::acquire_refusing_reclaim(outer.path(), "unobserved");
    let root = scratch.root().to_path_buf();

    let outcome = std::panic::catch_unwind(AssertUnwindSafe(move || {
        let _dropped_while_unwinding = scratch;
        panic!("{UNDER_TEST}");
    }));
    // The control: a refusal that had removed the tree anyway would leave
    // nothing for the arm under test to report.
    let survived = confirmed_present(&root);

    drop(outer);
    let reclaimed = confirmed_absent(&root);

    assert!(
        survived,
        "the refusing remover removed the tree anyway, so nothing here was measured"
    );
    let message = panic_message(&outcome.expect_err("the closure panics"));
    assert_eq!(
        message, UNDER_TEST,
        "an unobserved fixture's reclaim failure replaced the failure under test"
    );
    assert!(
        reclaimed,
        "the outer guard did not take the tree its refused child left behind"
    );
}

/// A clone shares one tree, one owner and one token; the last holder reclaims.
///
/// This is the protocol `open_syncs_surviving_prefix_before_any_recovery_effect`
/// and `open_sync_failure_refuses_resumably_with_no_fold_derived_effect` depend
/// on: each keeps `fixture.paths` and drops the fixture, and the log they then
/// reopen is the one in the tree that drop must not have taken.
#[test]
fn a_cloned_scratch_shares_one_tree_and_the_last_holder_reclaims_it() {
    // The token is spent BY VALUE. This coercion does not typecheck against a
    // signature that borrowed it — under which one token would authorise any
    // number of deletions — so the refusal is the compiler's, on every build,
    // rather than a sentence in a comment.
    let _spends_by_value: fn(ScratchTreeOwnership) -> Result<(), ScratchReclaimFailure> =
        remove_scratch_tree;

    let first = Scratch::acquire("shared");
    let root = first.root().to_path_buf();
    let second = first.clone();

    assert_eq!(
        first.root(),
        second.root(),
        "a clone acquired a second tree instead of sharing one"
    );
    assert!(
        std::ptr::eq(&*first, &*second),
        "both handles must deref to one `RunPaths`, not to two copies of it"
    );
    assert_eq!(second.holders(), 2, "two handles, one owner");

    // Exactly the fresh-process shape: the earlier holder goes, the tree stays.
    drop(first);
    assert_eq!(second.holders(), 1, "one handle left");
    assert!(
        confirmed_present(&second.public) && confirmed_present(&second.private),
        "dropping one holder of a shared tree reclaimed it; the fresh-process \
         tests read the log after exactly this drop"
    );

    drop(second);
    assert!(
        confirmed_absent(&root),
        "the last holder did not reclaim the shared tree"
    );
}

/// An absence claim is proof, not a stat that declined to answer.
///
/// `Path::exists` folds every stat error into `false`, so an absence assertion
/// written on it passes on a permission denial, an IO error or a Windows
/// sharing violation — reporting a tree as reclaimed on the evidence that the
/// filesystem refused to say. [`confirmed_absent`] reads conjunct 12's
/// predicate instead: only `NotFound` is proof.
///
/// The two disagree only where a stat *errors without being* `NotFound`, so
/// that is what the third case arranges. An interior NUL is the one path shape
/// both hosts refuse without touching the filesystem — measured as
/// `InvalidInput` here and on the Windows guest — which is why it is used
/// rather than a chmod this `TOPOLOGY_MODULE` may not perform or an
/// under-a-file stat the Windows guest reports as `NotFound`
/// (`PR77-WIN-UNDECIDABLE-STAT-ORACLE`).
#[test]
fn confirmed_absence_is_proof_rather_than_a_stat_that_declined_to_answer() {
    let scratch = Scratch::acquire("confirmed-absence");

    // Present, and therefore not absent.
    assert!(
        confirmed_present(&scratch.public),
        "the public half is there"
    );
    assert!(
        !confirmed_absent(&scratch.public),
        "a directory that is there was reported as provably gone"
    );

    // Absent, provably: `NotFound` is the one answer that is proof.
    let never_written = scratch.public.join("report.json");
    assert!(
        confirmed_absent(&never_written),
        "a path that was never created is provably absent"
    );
    assert!(!confirmed_present(&never_written), "and is not present");

    // UNDECIDABLE — the whole of the difference between the two predicates.
    let undecidable = scratch.public.join("a\0b");
    let kind = std::fs::symlink_metadata(&undecidable)
        .err()
        .map(|error| error.kind());
    assert!(
        matches!(kind, Some(kind) if kind != std::io::ErrorKind::NotFound),
        "this witness needs a stat that errors without being `NotFound`; this \
         host answered {kind:?}"
    );
    // The predicate this file may not use, shown answering the wrong way. It is
    // the negative control, and the only appearance of `exists` here.
    assert!(
        !undecidable.exists(),
        "`Path::exists` renders an undecidable stat as `false` — the reading \
         this file replaced"
    );
    assert!(
        !confirmed_absent(&undecidable),
        "a stat that declined to answer was read as proof of absence, which is \
         a leak spelled as a reclaim"
    );
    assert!(
        !confirmed_present(&undecidable),
        "and it is not proof of presence either"
    );
}

/// A dropped fixture reclaims its tree, after `log`'s handle is closed.
///
/// `Fixture.paths` is declared **last**, and struct fields drop in declaration
/// order, so the guard runs after `log` — which holds an open handle on
/// `events.jsonl` inside the very tree being removed. Windows refuses to remove
/// a directory while a handle beneath it is open, so the wrong field order
/// turns every fixture drop on that host into a failed reclaim, which this
/// file's `Drop` raises.
///
/// On Linux this passes under either order; it is the Windows leg of the matrix
/// that measures it, which is stated rather than claimed.
#[test]
fn a_dropped_fixture_reclaims_its_tree_after_the_log_handle_is_closed() {
    let mut fixture = Fixture::started("fixture-drop");
    let root = fixture.paths.root().to_path_buf();
    fixture
        .emit(budget_body())
        .expect("a second durable line, so the log handle has been written through");
    assert!(
        confirmed_present(&fixture.log_path()),
        "the log is open inside the tree about to be reclaimed"
    );

    drop(fixture);
    assert!(
        confirmed_absent(&root),
        "a fixture left its tree behind; on Windows this is what a `paths` \
         declared before `log` costs"
    );
}
