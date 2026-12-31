// Allowlist placement: the **funnel section** of `effects/allowlist.toml`, by
// attachment to `src/workspace_manager.rs` -- the shape
// `src/runner/container/tests.rs` established for a funnel's own test module.
// This suite drives the site-taking APIs and plants the residue they are meant
// to find, so it names `fs::write`, `fs::create_dir_all`,
// `std::process::Command` and `println!` directly.
//
// `PR6-LANEF-004`: a Rust lint level is scoped by the MODULE TREE and not by
// the file, so without an attribute here the parent's inner allow would reach
// this file silently and no reviewed record would name the file doing the work.
// All three are needed and all three are measured; none is inherited.
// `decisions.effect_site_inventory.mechanism` (2).
#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;
// The `m4-workspace` split moved the path-hygiene predicates into a child, and
// `use super::*` reaches the parent's namespace only. `is_reparse_point` is the
// one item this suite drives that the parent does not call itself -- both
// platform arms are asserted here directly -- so it is named through the
// child's own `pub(super)` surface. No test is renamed, no assertion changes
// and no body moves; this line is the whole of what the extraction owes this
// file.
use super::containment::is_reparse_point;

use std::collections::BTreeSet;

// The repository fixture and the three Git helpers are `fixture`'s, not
// this module's: `src/engine/topology/**` needs them too and cannot reach
// an effect primitive of its own. See that module for why they moved.
use super::fixture::{
    Fixture, REPLACEMENT_DISABLED_EXIT, REPLACEMENT_WITNESS, ReplacementLiveness,
    ambient_replacement_controls, as_git_writes_it, assert_replacement_controls_pinned, create_dir,
    died_by_abort, died_by_kill, environment_without_ambient_replacement_controls,
    fan_out_directory, git, git_os, git_out, replacement_liveness, run_kill_child,
    run_kill_child_within, run_replacement_witness_child, scratch, tear_registration,
    without_ambient_replacement_controls, write_file, write_include_path,
};

/// `value`, which the fixture read from Git, as the [`ObjectId`] every
/// snapshot input is built from.
fn oid(value: &str) -> ObjectId {
    ObjectId::new(value.to_owned()).expect("an id the fixture read from Git")
}
// The observing scratch tree: its drop reclaims the directory and reports a
// reclaim that failed, where `scratch` above hands back a bare path nothing
// removes. The `canonical_prefix` tests below (and two `dot_dot` tests in
// `containment_and_replay`) build no repository, so this is the fixture they
// take.
use crate::rundir::scratch_tree::acquire;
// The slot-component grammar, named so the run-id restatement of it can be
// held to the same verdicts.
// Named here rather than borrowed from the parent's import list. The split
// moved the items that needed them into children -- the hook observers, the
// residue classifier, the slot vocabulary and the changed-path decoder -- so
// `src/workspace_manager.rs` no longer imports these and `use super::*` no
// longer carries them. Same names, same crate paths, no new dependency.
//
// `OsStr` is named here for the same reason as the rest -- the root pruned
// `use std::ffi::{OsStr, OsString};` to `OsString`. It carried a `#[cfg(unix)]`
// while its only call site was inside a `#[cfg(unix)]` test: on Windows the
// item was compiled out and an ungated import is an `unused_imports` error
// under the Windows legs' `-D warnings`. `hostile_replacement_environments` names it
// on both platforms, so the gate is gone -- and it was the gate that broke the
// three Windows legs of CI while ubuntu and macos were green, which is the one
// thing this box cannot measure for itself.
use std::ffi::OsStr;
use std::sync::{Arc, Mutex};

use crate::topology::effects::{
    ClassHistogram, Evidence, EvidenceLabel, HookHarness, Injection, InjectionMode, ObjectResidue,
    ResidueElement, ResourceRow, SamplingRecord, SnapshotSite, SyntheticRecord,
};
use crate::topology::paths::GitPath;

// The replacement-isolation witnesses run a **role process** over a snapshot,
// which is the half `command`'s own isolation never covered. They need the
// production runner and the production request builder, not a `Command` of
// their own: what is being asserted is that `HostEnvironment::compose` puts the
// pair in the vector `HostRunner::run` installs after `env_clear`.
use crate::agent::ProcessOutput;
use crate::runner::host::{HostEnvironment, HostRunner, KeyCase, ObjectGraph};
use crate::runner::invocation::{AttemptRole, InvocationId};
use crate::runner::{CommandSpec, Runner};
use crate::topology::events::{AttemptNumber, GenerationId};
use crate::topology::registry::TaskKey;

/// A harness that answers `Proceed` and records everything.
fn harness() -> (HarnessEffects, Arc<Mutex<HookHarness>>) {
    let shared = Arc::new(Mutex::new(HookHarness::new()));
    (HarnessEffects::new(Arc::clone(&shared)), shared)
}

fn refusal_of(error: &UpstrokeError) -> String {
    error.to_string()
}

/// Every site the four groups this lane owns declare, derived from the
/// enums rather than written out. A group that grows a variant grows this.
fn lane_sites() -> Vec<EffectSiteId> {
    EffectSiteId::all()
        .into_iter()
        .filter(|site| {
            matches!(
                site,
                EffectSiteId::Worktree(_)
                    | EffectSiteId::Snapshot(_)
                    | EffectSiteId::Ref(_)
                    | EffectSiteId::Object(_)
            )
        })
        .collect()
}

// -----------------------------------------------------------------------
// R18: repo_key and the execution root
// -----------------------------------------------------------------------

/// The claim boundary: a root another actor puts at the path after every check
/// a caller can make and before the leaf is created — here at the funnel's
/// `Before` phase, the last point before the primitive — is refused as
/// unclaimed, and nothing in it changes: not the five empty scaffolding
/// directories that look exactly like a run's own, not its modes, not a file
/// beside them. And a link at the leaf is refused without being followed.
#[test]
fn a_root_that_appears_at_the_claim_boundary_is_refused_and_left_as_it_was() {
    struct PlantAtBefore {
        root: PathBuf,
        with_a_file: bool,
        planted: Option<Vec<(PathBuf, String)>>,
    }

    impl EffectHooks for PlantAtBefore {
        fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
            if site == EffectSiteId::Worktree(WorktreeSite::CreateExecutionRoot)
                && phase == HookPhase::Before
                && self.planted.is_none()
            {
                for directory in SCAFFOLDING {
                    fs::create_dir_all(self.root.join(directory)).expect("another actor's root");
                }
                if self.with_a_file {
                    fs::write(self.root.join("theirs.txt"), b"another actor's bytes")
                        .expect("another actor's file");
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt as _;
                    fs::set_permissions(&self.root, fs::Permissions::from_mode(0o750))
                        .expect("its own mode");
                }
                self.planted = Some(root_state(&self.root));
            }
            Injection::Proceed
        }

        fn refusal_cause(&self) -> Option<String> {
            None
        }
    }

    for (tag, with_a_file) in [
        ("fresh-root-foreign", false),
        ("fresh-root-foreign-file", true),
    ] {
        let fixture = Fixture::new(tag);
        let root = fixture.manager.execution_root().to_path_buf();
        let mut hooks = PlantAtBefore {
            root: root.clone(),
            with_a_file,
            planted: None,
        };
        let failure = FreshExecutionRoot(&fixture.manager)
            .create_execution_root(&mut hooks)
            .expect_err("a root already at the path is refused");
        assert!(
            matches!(failure, FreshRootFailure::Unclaimed(_)),
            "{tag}: not this caller's: {failure:?}"
        );
        assert_eq!(
            Some(root_state(&root)),
            hooks.planted,
            "{tag}: the other actor's root changed"
        );
    }

    #[cfg(unix)]
    {
        let fixture = Fixture::new("fresh-root-link");
        let root = fixture.manager.execution_root().to_path_buf();
        let target = fixture.root.join("link-target");
        fs::create_dir_all(&target).expect("the link's target");
        fs::create_dir_all(root.parent().expect("a parent")).expect("the namespace");
        std::os::unix::fs::symlink(&target, &root).expect("a link at the leaf");
        let failure = FreshExecutionRoot(&fixture.manager)
            .create_execution_root(&mut NoHooks)
            .expect_err("a link at the leaf is refused");
        assert!(
            matches!(failure, FreshRootFailure::Unclaimed(_)),
            "not this caller's: {failure:?}"
        );
        assert_eq!(
            fs::read_link(&root).expect("the link is still there"),
            target
        );
        assert_eq!(
            fs::read_dir(&target).expect("the target").count(),
            0,
            "nothing was made through the link"
        );
    }
}

// -----------------------------------------------------------------------
// The containment refusals — real temp repositories, one test per reason
// -----------------------------------------------------------------------

#[cfg(unix)]
#[test]
fn a_symlink_below_the_private_root_refuses_the_execution_root() {
    let fixture = Fixture::new("symlink-chain");
    let workspaces = fixture
        .private
        .canonicalize()
        .expect("canonical")
        .join("workspaces");
    let elsewhere = fixture.root.join("elsewhere");
    fs::create_dir_all(&elsewhere).expect("target directory");
    std::os::unix::fs::symlink(&elsewhere, &workspaces).expect("plant the symlink");

    let error = fixture
        .manager
        .create_execution_root(&mut NoHooks)
        .expect_err("a reparse point on the chain refuses");
    let message = refusal_of(&error);
    assert!(
        message.contains("symlink or reparse point"),
        "the refusal must name its reason, not merely fail: {message}"
    );
    assert!(
        message.contains(&workspaces.display().to_string()),
        "and name the component: {message}"
    );
    assert!(
        !fixture.manager.execution_root().exists(),
        "and perform no effect"
    );
}

/// `PR28-NOTFOUND-NOT-CONVERGENCE`. A removal whose path is already gone has
/// achieved what it was asked to achieve. Before the fix this returned
/// `Err(NotFound)`, and `remove_worktree` would then skip the Git-admin
/// cleanup that follows it for a tree that was already deleted.
///
/// On Windows the sequence needs no second actor: an attempt answers
/// `ERROR_ACCESS_DENIED` for a delete-pending name, the last handle closes,
/// and the next attempt finds nothing. Verified red before the fix by a
/// scratch test on the guest, which asserted `is_err()` and passed.
#[test]
fn removing_a_path_that_is_already_gone_is_convergence_not_failure() {
    let tree = scratch("already-gone");
    let root = tree.path();
    fs::create_dir_all(root).expect("fixture root");
    let absent = root.join("no-such-tree");
    assert!(!absent.exists(), "the fixture must not create it");
    assert!(
        remove_tree_once_handles_close(&absent).is_ok(),
        "a path that is already gone is the outcome a removal wanted"
    );
    // And the ordinary case still works, so the arm above has not been
    // widened into "every error is success".
    let present = root.join("a-tree");
    fs::create_dir_all(present.join("nested")).expect("a tree to remove");
    assert!(remove_tree_once_handles_close(&present).is_ok());
    assert!(!present.exists(), "and it is actually gone");
}

/// A process the engine killed can still be closing its handles, and on Windows
/// that makes `remove_dir_all` answer `ERROR_SHARING_VIOLATION` for a worktree
/// that is about to become removable. `remove_worktree` retries across that
/// window rather than reporting a hard `Filesystem` failure.
///
/// This is the deterministic form of what the residue sampler hits at random:
/// the sampler kills a real `git` child at an unseeded point and *sometimes*
/// leaves a handle, so it proves the condition exists but cannot be re-run to
/// prove a fix. Here the handle is held on purpose.
///
/// **The oracle is the attempt count, not the clock and not the outcome.** Both
/// cases assert that the removal made more than one attempt, reading the count
/// from `fixture::observe_removal_attempts`; the primitive records an attempt
/// after it has returned and before its result is interpreted. Everything else
/// in this test exists to make that count mean something.
///
/// The first version had no such reading and could not get one: nothing outside
/// the loop can see an attempt, and the funnel's `Before` phase — the closest
/// seam a test otherwise has — fires *before* the primitive is entered. So the
/// closing case asserted the retry indirectly, by expecting a removal to
/// succeed against a handle it *believed* was open on the first attempt. That
/// belief is a scheduling assumption, and the frontier pass on `86fa1d8` showed
/// it is unsound in both directions:
///
/// * **The retry-deleted mutant survived.** Deschedule the remover between the
///   hook and the loop, let the holder's timed release expire first, and the
///   single remaining attempt succeeds unaided. `ATTEMPTS = 1` then passes.
/// * **And correct code could fail.** The same interleaving, unmutated, is a
///   removal that never needed the retry, which the old oracle also could not
///   tell from one that did.
///
/// Reading the count settles both, and the release is now driven from the same
/// seam. The holder does not close on a timer or on the funnel's signal; it
/// closes when it is told that **attempt 1 has already completed**, and the
/// observer then waits for the close before letting the loop continue. So
/// attempt 1 provably ran with the handle open, attempt 2 provably ran after it
/// closed, and neither fact depends on which thread the scheduler favours. The
/// 300ms hold and the five-second timer that preceded it are both gone, and
/// with them `FIND-109-CLOSING-CASE-HOLDER-STARVATION`, which existed only
/// because the release could not be ordered against an attempt.
///
/// The **held** case is the other half, and it is where the retry has to stop:
/// a handle held past the whole budget is a locked worktree, and reporting it
/// is the behaviour a retry that waits forever would destroy. That case never
/// releases until the assertions have run, so "was the handle still open?" is
/// not a question about scheduling there — the only thing that can close it is
/// `Holder`'s drop.
///
/// **Every wait is bounded, and bounded by one deadline rather than one each.**
/// `FAIL_SAFE` is taken once, before the holder starts, and every receive in
/// the test and in the holder waits only for what is left of it. The previous
/// shape gave each of the holder's two receives its own 600 seconds, so a
/// wedged removal could hold the job for twenty minutes and be killed by the
/// Windows job timeout with no verdict at all — which is the opposite of what a
/// fail-safe is for. `CODING_STANDARDS.md` §12.
#[cfg(windows)]
#[test]
fn a_worktree_whose_killed_child_is_still_closing_is_removed_not_refused() {
    use std::os::windows::fs::OpenOptionsExt as _;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;
    use std::time::Instant;

    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION};
    use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

    /// One deadline for the whole of one case, and the only wall clock left.
    ///
    /// It converts a wedge into a verdict: if the retry ever became unbounded,
    /// removal would never return, the holder would never be released and the
    /// test would hang to the CI job timeout with nothing to read. Taken once
    /// and shared, so the *sum* of every wait is bounded by it — the shape it
    /// replaces gave two receives 600 seconds each, and nearly twenty minutes
    /// is longer than the Windows job has.
    ///
    /// **What a fire establishes is the bound it crossed, and not the reason.**
    /// An unbounded retry and a thread that stopped being scheduled read
    /// identically from here. The assertions say only the former and quote the
    /// elapsed time so a reader can tell them apart.
    ///
    /// Ten minutes is a wedge detector, not a percentile. Two minutes was tried
    /// and fired on a full-suite run of a loaded guest — `CODING_STANDARDS.md`
    /// §12's own warning, that a bound short enough to expire on a loaded
    /// runner has become the signal itself. Measured with the whole suite
    /// running, the locked case's `remove_worktree` returns in **1.0s** unpinned
    /// and **6.5–7.6s** pinned to 4 CPUs at `--test-threads=16`.
    const FAIL_SAFE: std::time::Duration = std::time::Duration::from_secs(600);

    /// Releases the holder, waits for it, joins it, and re-raises its panic.
    ///
    /// Every clause of that sentence was got wrong at least once, and the last
    /// frontier pass named the two that survived. Dropping a `JoinHandle` only
    /// detaches its thread, so a failing assertion left `Fixture::drop` — one
    /// best-effort `remove_dir_all` that ignores its result — racing a handle
    /// that had not closed. Discarding the join result makes a holder panic
    /// invisible: the file drops, the closing case can then succeed without ever
    /// exercising a retry, and §10 asks that a worker panic be a *defined*
    /// outcome. And the shape before this one **signalled too early** — the
    /// worker sent on `finished` from inside its own body, so a deschedule
    /// between that send and the thread's end left this `Drop` past its wait and
    /// inside an unbounded `join`, with the deadline no longer applying.
    ///
    /// So the readiness signal is now the channel's **disconnection** and
    /// nothing is ever sent on it: the `Sender` is moved into the worker's
    /// closure and drops when that closure does, which is after the body has
    /// returned — on a panic as well as on a normal return. `Disconnected`
    /// therefore means the body is finished and the `join` that follows waits
    /// only for thread teardown. `standards/12_standards_tests.md`'s readiness
    /// rule, applied to a thread rather than a file: the signal is published by
    /// the completion of the state it announces, never alongside it.
    ///
    /// **On expiry it still joins.** §12 wants the wait bounded and §10 forbids
    /// the detached worker, and when a worker is genuinely wedged those pull
    /// apart: the only way not to wait is to abandon the handle. This resolves
    /// it in §10's favour and pays for it by reporting *first* — the diagnostic
    /// is on stderr before the join is entered, so an operator whose job is then
    /// killed by its own timeout still learns why, which is exactly what
    /// detaching would deny them. The expiry is also close to unreachable by
    /// construction: the holder's only wait is on the channel this `Drop`
    /// disconnects one line earlier.
    ///
    /// Declared *after* the fixture, so it drops *before* it.
    struct Holder {
        close_now: Option<mpsc::Sender<()>>,
        finished: Option<mpsc::Receiver<()>>,
        handle: Option<std::thread::JoinHandle<()>>,
        deadline: Instant,
    }

    impl Drop for Holder {
        fn drop(&mut self) {
            // First, always: the holder's only wait is on this channel, so
            // joining ahead of the disconnect is the deadlock.
            drop(self.close_now.take());
            let Some(handle) = self.handle.take() else {
                return;
            };
            let mut wedged = false;
            if let Some(finished) = self.finished.take() {
                match finished.recv_timeout(self.deadline.saturating_duration_since(Instant::now()))
                {
                    // Nothing is ever sent on this channel. `Disconnected` is the
                    // worker's closure being dropped, which happens after its body
                    // has returned -- by a normal return or by a panic -- so the
                    // join below waits only for thread teardown.
                    Err(mpsc::RecvTimeoutError::Disconnected) => {}
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        wedged = true;
                        // Reported *before* the join, not after: if the worker is
                        // genuinely wedged the join will not return and the job
                        // will be killed by its own timeout, and this line is then
                        // the only thing that says why. Detaching instead would
                        // leave no worker to observe at all, which is the failure
                        // `standards/10_standards_concurrency.md` names.
                        eprintln!(
                            "the holder had not finished within {FAIL_SAFE:?} of this case \
                             starting; joining it anyway rather than detaching it, so this \
                             message may be the last output of the job"
                        );
                    }
                    // Unreachable: the sender is moved into the worker and never
                    // used. Treated as "finished" rather than asserted, because a
                    // `Drop` is the wrong place to discover a contradiction.
                    Ok(()) => {}
                }
            }
            let joined = handle.join();
            if let Err(payload) = joined {
                if std::thread::panicking() {
                    eprintln!(
                        "the holder thread panicked while the test was already unwinding; its \
                         payload cannot be re-raised without aborting"
                    );
                } else {
                    std::panic::resume_unwind(payload);
                }
            } else if wedged && !std::thread::panicking() {
                panic!(
                    "the holder did not finish within {FAIL_SAFE:?} of this case starting, and \
                     the join that followed did return -- so the wait was bounded and the worker \
                     was not detached, but something held it past the deadline"
                );
            }
        }
    }

    /// The closing window this control is sized against: a killed process whose
    /// last handle clears 300ms after the removal starts.
    ///
    /// It is the test's own number, not production's, which is what keeps the
    /// assertion below from being a self-oracle.
    const HOLD: std::time::Duration = std::time::Duration::from_millis(300);

    // The floor the retry budget has to clear, *derived* rather than restated:
    // covering `HOLD` at `STEP` per attempt takes `HOLD / STEP` of them. With
    // production's 25ms that is 12, against a budget of 40.
    //
    // Asserting only "more than one attempt" was not enough, and the frontier
    // pass proved it: cut `ATTEMPTS` from 40 to 2 and the closing case still
    // passes -- attempt 1 hands over, attempt 2 succeeds -- while the engine
    // would now refuse a real handle closing after 300ms about one 25ms interval
    // in. Deriving the floor from the two quantities that produce it means a
    // budget too small to tolerate `HOLD` fails here, and means the test still
    // says nothing about the exact value of `ATTEMPTS`, which is production's to
    // choose.
    let floor = u32::try_from(HOLD.as_millis() / STEP.as_millis())
        .expect("the derived attempt floor fits in the counter the seam reports");
    assert!(
        floor > 1,
        "the floor must be a real budget rather than the 'more than one attempt' this replaces:          HOLD {HOLD:?} over STEP {STEP:?} gives {floor}"
    );

    // `true`: a process whose last handle closes once `floor` attempts have
    // provably run, which is the window the retry exists to cross. `false`: one
    // that is still holding when the assertion runs, which is a locked worktree
    // however many attempts the loop spent reaching that conclusion.
    for (releases_after_the_floor, expected_removal) in [(true, true), (false, false)] {
        let fixture = Fixture::created("closing-handle");
        let slot = fixture.task("alpha", 1);
        fixture
            .manager
            .write_intent(&mut NoHooks, &slot)
            .expect("the intent must be durable");
        // The worktree is the instance the add made, at the path it returns:
        // this incarnation's, named with its tag. The slot's untagged spelling
        // names no checkout the manager makes (the follow-up C record, §4.2),
        // so nothing exists there and a file cannot be planted under it.
        let target = fixture
            .manager
            .add_worktree(&mut NoHooks, &slot, &fixture.head)
            .expect("the worktree the killed child was working in");

        // A file inside the worktree, held open with the sharing mode a running
        // process has. Opened on another thread so the handle outlives this
        // statement -- exactly the shape of a process that has exited while its
        // last handle is still closing.
        let held = target.join("held-by-the-dying-child");
        fs::write(&held, b"bytes the child had open").expect("plant the file");

        let case_began = Instant::now();
        let deadline = case_began + FAIL_SAFE;
        // Milliseconds into the case at which the removal's first attempt
        // returned; 0 means it never made one. The fail-safe's diagnostic reads
        // it, because "the fail-safe fired" and "the removal was slow" are two
        // different facts and the old assertion asserted the second from the
        // first.
        let first_attempt_ms = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let (opened, ready) = mpsc::channel::<()>();
        let (close_now, may_close) = mpsc::channel::<()>();
        let (closed, has_closed) = mpsc::channel::<()>();
        let (finished_here, finished) = mpsc::channel::<()>();
        let fail_safe_fired = Arc::new(AtomicBool::new(false));
        let fired = Arc::clone(&fail_safe_fired);
        let close_never_seen = Arc::new(AtomicBool::new(false));

        let held_by_the_child = held.clone();
        let handle = std::thread::spawn(move || {
            // `FILE_SHARE_READ` alone, deliberately: Rust's `File::open` asks for
            // `FILE_SHARE_DELETE` too, and a handle that shares deletion does not
            // block one -- the first version of this test removed the worktree
            // happily and proved nothing. A `git` child holds its files without
            // delete sharing, which is what makes the kernel answer
            // `ERROR_SHARING_VIOLATION`.
            let file = fs::OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .open(&held_by_the_child)
                .expect("hold the file open the way a git child does");
            opened.send(()).expect("announce the handle is held");
            // `Ok(())` is the closing case, told from inside the loop that an
            // attempt has completed. `Disconnected` is the held case, where the
            // only thing that closes this handle is `Holder`'s drop, after the
            // assertions have run -- and during an unwind too, so a failing
            // assertion does not leave the tree locked against the fixture's own
            // cleanup. `Timeout` is the fail-safe, recorded rather than acted on
            // so the assertion below can name it.
            if let Err(mpsc::RecvTimeoutError::Timeout) =
                may_close.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                fired.store(true, Ordering::SeqCst);
            }
            drop(file);
            // Best-effort: an error means the observer is already gone, which is
            // not this thread's business to report.
            let _ = closed.send(());
            // `finished_here` is never sent on. It is moved into this closure so
            // that its *drop* -- after this body returns, on a panic as well as
            // on a normal return -- is what tells `Holder` the body is over. See
            // that guard's doc: signalling from inside the body announced a
            // completion that had not happened.
            drop(finished_here);
        });
        // After `fixture`, so it drops before it. Nothing below may `join` this
        // thread by hand: the guard owns every half precisely so the
        // disconnect-then-wait-then-join order holds on every path out.
        // Cloned before the guard takes the original, because the closing
        // case's observer needs one of its own. The held case drops it below:
        // that channel disconnects only when the *last* sender goes, and the
        // guard's is meant to be the last.
        let observer_may_tell = close_now.clone();
        let _holder = Holder {
            close_now: Some(close_now),
            finished: Some(finished),
            handle: Some(handle),
            deadline,
        };
        // Declared after the guard, so it drops *before* it: the closing case's
        // observer owns a second sender, and the held case's channel cannot
        // disconnect until every sender is gone.
        // Both observers record when the removal actually entered the loop, so a
        // fail-safe fire can be told apart from a removal that never began.
        let began = Arc::clone(&first_attempt_ms);
        let stamp = move || {
            let ms = u64::try_from(case_began.elapsed().as_millis()).unwrap_or(u64::MAX);
            // `.max(1)` so "the first attempt landed inside the first
            // millisecond" is never confused with the 0 that means "never".
            let _ = began.compare_exchange(0, ms.max(1), Ordering::SeqCst, Ordering::SeqCst);
        };
        let observing = if releases_after_the_floor {
            let tell = observer_may_tell;
            let wait_for_the_close = has_closed;
            let unseen = Arc::clone(&close_never_seen);
            super::fixture::observe_removal_attempts(Box::new(move |attempt| {
                if attempt == 1 {
                    stamp();
                }
                if attempt != floor {
                    return;
                }
                // Ordered against an attempt rather than against a clock: every
                // attempt up to and including this one has already returned, so
                // each ran with the handle open, and waiting for the close here
                // means the next attempt runs after it. Both facts hold whatever
                // the scheduler does, and holding for `floor` attempts rather
                // than one is what makes the budget itself the subject.
                let _ = tell.send(());
                if wait_for_the_close
                    .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .is_err()
                {
                    unseen.store(true, Ordering::SeqCst);
                }
            }))
        } else {
            // Neither is wanted here, and both must go before the wait below:
            // the sender would keep `may_close` connected past the guard's
            // drop, which is the hang the deadline would then have to catch.
            drop(observer_may_tell);
            drop(has_closed);
            super::fixture::observe_removal_attempts(Box::new(move |attempt| {
                if attempt == 1 {
                    stamp();
                }
            }))
        };
        ready
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("the handle is held before removal is attempted");

        let started = Instant::now();
        let outcome = fixture.manager.remove_worktree(&mut NoHooks, &slot);
        let took = started.elapsed();
        let attempts = observing.count();

        // Read before the outcome is interpreted, so the diagnostic names the
        // real fault rather than whatever the freed handle then permitted.
        //
        // The fail-safe measures the case, which starts before removal does, so
        // firing does NOT by itself mean the removal was slow: this thread could
        // simply not have been scheduled to enter the funnel. The two are told
        // apart by whether an attempt was ever recorded, and the message says
        // which happened rather than asserting the one from the other -- that
        // conflation is `SOL-8D4-03`.
        if fail_safe_fired.load(Ordering::SeqCst) {
            let entered_at = first_attempt_ms.load(Ordering::SeqCst);
            assert!(
                entered_at != 0,
                "the fail-safe expired {FAIL_SAFE:?} after this case began and the removal had \
                 not completed a single attempt by then, so this thread was never scheduled to \
                 reach the retry at all. That is a scheduling failure of the test and says \
                 nothing about how long a removal took: it returned in {took:?} as {} after \
                 {attempts} attempt(s)",
                if outcome.is_ok() { "Ok" } else { "Err" }
            );
            panic!(
                "the fail-safe expired {FAIL_SAFE:?} after this case began with removal still \
                 inside the funnel -- its first attempt completed {entered_at}ms into the case, \
                 so the bound was spent on the removal and not on reaching it. Removal then \
                 returned in {took:?} as {} after {attempts} attempt(s). That establishes the \
                 bound it crossed and not the reason for it: an unbounded retry is why this \
                 bound exists, but a remover that stopped being scheduled reads the same",
                if outcome.is_ok() { "Ok" } else { "Err" }
            );
        }
        assert!(
            !close_never_seen.load(Ordering::SeqCst),
            "the holder never reported closing the handle within {FAIL_SAFE:?}, so the attempts \
             after the first ran against an unknown state and this run measured nothing: \
             {attempts} attempt(s) in {took:?}"
        );
        // The whole oracle. Both cases require a real retry, so the mutant that
        // deletes it (`ATTEMPTS = 1`) fails here by the count -- not by whether
        // a handle happened to still be open when the single attempt ran, which
        // is a race the test used to be on the wrong side of.
        assert!(
            attempts > floor,
            "the removal's budget must cover the closing window this control is sized against: \
             the loop reported {attempts} attempt(s) in {took:?}, and {HOLD:?} at {STEP:?} per \
             attempt needs more than {floor}. A count at or below the floor means the budget is \
             too small to tolerate a handle that clears in {HOLD:?} -- or, at one attempt, that \
             the retry is gone or the primitive was never entered"
        );

        if expected_removal {
            outcome.expect("removal retries across the closing handle");
            assert!(
                !target.exists(),
                "and the worktree is actually gone, not merely un-refused"
            );
        } else {
            // The wording is deliberately not the one this assertion carried
            // while the handle was held on a five-second timer. That message is
            // the recorded fingerprint of a retired flake, and a failure here now
            // means removal succeeded against a handle that was provably *still
            // open* -- a defect, not a scheduling artifact. Reusing the text
            // would invite the next reader to discount it.
            let error = outcome.expect_err(
                "a handle still held when removal returns is a locked worktree, not a \
                 closing one, and must be reported rather than waited on forever",
            );
            assert!(
                target.exists(),
                "and the worktree is still there, which is what the error says: {}",
                refusal_of(&error)
            );
            // `Filesystem`, and the operation is matched rather than assumed.
            // Master's sweep of this module split the two variants by §7's
            // operation-context rule -- a removal that fails did not fail to
            // *read* -- so `remove_worktree` now maps this failure to
            // `Filesystem { operation: "remove" }`. That split reached this
            // branch through a base merge that was textually clean, which is
            // why the destructure below went on compiling against a variant the
            // engine no longer returns: `code` and the path both fell to `None`
            // and the two assertions after them could not pass on any run.
            let (refused_path, code) = match &error {
                UpstrokeError::Filesystem {
                    operation: "remove",
                    path,
                    source,
                } => (Some(path.as_path()), source.raw_os_error()),
                _ => (None, None),
            };
            assert!(
                matches!(
                    code,
                    Some(code)
                        if code == ERROR_SHARING_VIOLATION as i32
                            || code == ERROR_ACCESS_DENIED as i32
                ),
                "the refusal must be the kernel's answer about the held handle: {}",
                refusal_of(&error)
            );
            // ...and it must have come from the removal itself. Neither the code
            // nor the variant alone says so. `revalidate_removal` runs before
            // the funnel is entered and reports its own failures -- an
            // unreadable `.git/worktrees` answers error 5 too -- leaving the
            // target on disk, so the `exists` assertion above would hold without
            // the loop ever running; the variant now excludes *that* step, since
            // those failures are reads and stay `Io`, but not the funnel's other
            // removals, which carry the same operation against the `locked` file
            // and the admin directory. Only `remove_tree_once_handles_close`'s
            // error names the contained worktree, and `same_path` compares
            // directories rather than spellings, which is what the earlier path
            // cannot match.
            assert!(
                refused_path.is_some_and(|path| crate::util::same_path(path, &target)),
                "the refusal must name the worktree the loop failed to remove, so that it \
                 is the budget being reported and not an earlier step: {}",
                refusal_of(&error)
            );
        }
    }
}

/// The classifier's read of a registration marker across a delete-pending
/// name: the deterministic form of what CI's Windows leg met at random in
/// PR10's round 6 (`Worktree.Add`, one sample of eight, `locked: Access is
/// denied (os error 5)`), where a `git worktree add` the sampler had just
/// terminated still held the marker it was unlinking. The sampler proves the
/// condition exists and cannot be re-run to prove a fix; here the name is
/// held delete-pending on purpose, the way the removal control above holds
/// its file, and released against an attempt the seam reports rather than
/// against a clock (`PR109-ORACLE-OBSERVES-TIMING-NOT-ATTEMPTS`).
///
/// Two cases. **Closing**: the holder closes once the read's first attempt
/// has provably returned against the delete-pending name, so a later attempt
/// finds the name gone — the marker its deleter meant to remove — and the
/// populated worktree classifies `After`. **Held**: the name is held through
/// the classifier's whole budget, and the classifier answers `Internal` —
/// the lock the add holds, the class the inventory names for a `locked`
/// marker that stands — rather than the inspection error CI recorded, since
/// ST-07 requires every sampled residue classified. The attempt count is
/// asserted in both, so a read that never retried (one attempt, answering
/// the held class at once) fails the closing case by its answer and by its
/// count, and a read that propagated the error after the budget fails the
/// held case by its answer.
#[cfg(windows)]
#[test]
fn a_locked_marker_a_terminated_add_still_holds_is_read_across_its_closing_and_as_held_past_it() {
    use std::os::windows::fs::OpenOptionsExt as _;
    use std::os::windows::io::AsRawHandle as _;
    use std::sync::mpsc;
    use std::time::Instant;

    use windows_sys::Win32::Foundation::ERROR_ACCESS_DENIED;
    use windows_sys::Win32::Storage::FileSystem::{
        DELETE, FILE_DISPOSITION_FLAG_DELETE, FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
        FILE_DISPOSITION_INFO_EX, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        FileDispositionInfoEx, SetFileInformationByHandle,
    };

    /// One deadline per case, the wedge detector the removal control explains.
    const FAIL_SAFE: std::time::Duration = std::time::Duration::from_secs(600);

    let site = EffectSiteId::Worktree(WorktreeSite::Add);
    for (releases_after_the_first_attempt, expected) in [
        (true, ObjectResidue::After),
        (false, ObjectResidue::Internal),
    ] {
        let fixture = Fixture::created("held-locked-marker");
        let slot = fixture.task("alpha", 1);
        fixture
            .manager
            .write_intent(&mut NoHooks, &slot)
            .expect("the intent must be durable");
        let path = fixture
            .manager
            .add_worktree(&mut NoHooks, &slot, &fixture.head)
            .expect("a populated worktree, its add complete");
        let admin = git_dir_of(&path)
            .expect("the pointer reads")
            .expect("a populated worktree has a git dir behind its pointer");
        let locked = admin.join("locked");
        fs::write(&locked, b"initializing\n").expect("plant the add's own marker");
        let base = fixture.base.clone();
        let target = ResidueTarget::new(&base).at(&path).from_base(&fixture.head);
        assert_eq!(
            classify_object_residue(site, &target).expect("the classifier answers"),
            ObjectResidue::Internal,
            "premise: a readable `initializing` marker is the unpopulated class"
        );

        let deadline = Instant::now() + FAIL_SAFE;
        let (opened, ready) = mpsc::channel::<()>();
        let (close_now, may_close) = mpsc::channel::<()>();
        let (closed, has_closed) = mpsc::channel::<()>();
        let held = locked.clone();
        let holder = std::thread::spawn(move || {
            // The marking handle itself is what holds the name: a delete
            // disposition set through a handle that stays open leaves the
            // name in the directory, delete-pending, until that handle closes
            // -- the shape a terminated add's last unlink leaves behind. Not
            // `fs::remove_file`, which sets the disposition through a handle
            // of its own and closes it at once, so that the name is gone
            // before anything can meet it delete-pending (measured on the
            // guest: the premise below then read `NotFound`). The technique
            // is `runner::container::tests::windows_posix_delete_pending`'s.
            let file = fs::OpenOptions::new()
                .access_mode(DELETE)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
                .open(&held)
                .expect("hold the marker open for deletion");
            let disposition = FILE_DISPOSITION_INFO_EX {
                Flags: FILE_DISPOSITION_FLAG_DELETE | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
            };
            let size = u32::try_from(std::mem::size_of::<FILE_DISPOSITION_INFO_EX>())
                .expect("a small struct");
            // SAFETY: `file` is open for the duration of the call, `disposition`
            // is a fully initialised `FILE_DISPOSITION_INFO_EX` and `size` is
            // its size, which is the contract `FileDispositionInfoEx` documents.
            let set = unsafe {
                SetFileInformationByHandle(
                    file.as_raw_handle(),
                    FileDispositionInfoEx,
                    (&raw const disposition).cast(),
                    size,
                )
            };
            assert_ne!(
                set,
                0,
                "mark the held name delete-pending: {}",
                std::io::Error::last_os_error()
            );
            opened.send(()).expect("announce the delete-pending name");
            // `Ok` is the closing case, told from inside the read that its
            // first attempt has returned; `Disconnected` is the held case,
            // released after the classifier has answered; `Timeout` is the
            // fail-safe, and the join below re-raises whatever it left.
            let _ = may_close.recv_timeout(deadline.saturating_duration_since(Instant::now()));
            drop(file);
            let _ = closed.send(());
        });
        ready
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("the marker is delete-pending before the classifier runs");
        let premise = fs::read(&locked).expect_err("premise: a delete-pending name refuses a read");
        assert_eq!(
            premise.raw_os_error(),
            Some(ERROR_ACCESS_DENIED as i32),
            "premise: the kernel answers a read of a delete-pending name with error 5: {premise}"
        );

        let mut release = Some(close_now);
        let observing = if releases_after_the_first_attempt {
            let tell = release.take().expect("the closing case's release");
            super::fixture::observe_marker_read_attempts(Box::new(move |attempt| {
                if attempt != 1 {
                    return;
                }
                // Ordered against the attempt rather than a clock: attempt 1
                // has already returned against the delete-pending name, and
                // waiting for the close here means attempt 2 runs after it.
                let _ = tell.send(());
                let _ = has_closed.recv_timeout(deadline.saturating_duration_since(Instant::now()));
            }))
        } else {
            drop(has_closed);
            super::fixture::observe_marker_read_attempts(Box::new(|_| {}))
        };
        let answer = classify_object_residue(site, &target);
        let attempts = observing.count();
        drop(observing);
        // The held case's release, after the answer: the only thing that
        // closes its handle. Then the holder is joined on every path, so a
        // failing assertion never leaves the tree locked against the
        // fixture's own removal.
        drop(release);
        let joined = holder.join();
        if let Err(payload) = joined {
            std::panic::resume_unwind(payload);
        }

        let answer = answer.unwrap_or_else(|error| {
            panic!(
                "releases after the first attempt: {releases_after_the_first_attempt}: the \
                 classifier refused a marker a terminated add still holds, after {attempts} \
                 attempt(s): {error}"
            )
        });
        assert_eq!(
            answer, expected,
            "releases after the first attempt: {releases_after_the_first_attempt}: after \
             {attempts} attempt(s)"
        );
        if releases_after_the_first_attempt {
            assert!(
                attempts > 1 && attempts < ATTEMPTS,
                "the closing case is crossed by a retry, and before the budget is spent: \
                 {attempts} attempt(s) of {ATTEMPTS}"
            );
            assert!(
                !locked.exists(),
                "the delete-pending marker is gone once its holder closed"
            );
        } else {
            assert_eq!(
                attempts, ATTEMPTS,
                "the held case spends the whole budget before the marker is read as held"
            );
        }
    }
}

/// The Unix arm of the marker read makes exactly one attempt, and the seam
/// reports that one — the removal seam's Unix pin, for the classifier's
/// read: the retry and the held answer exist for the Windows control above,
/// so on every other leg this pins the seam where CI runs it every time, and
/// reads the two answers the Unix arm does give through the classifier.
#[cfg(not(windows))]
#[test]
fn a_marker_read_records_the_one_attempt_the_unix_arm_makes() {
    let site = EffectSiteId::Worktree(WorktreeSite::Add);
    let fixture = Fixture::created("marker-read-once");
    let slot = fixture.task("alpha", 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &slot)
        .expect("the intent must be durable");
    let path = fixture
        .manager
        .add_worktree(&mut NoHooks, &slot, &fixture.head)
        .expect("a populated worktree, its add complete");
    let admin = git_dir_of(&path)
        .expect("the pointer reads")
        .expect("a populated worktree has a git dir behind its pointer");
    let locked = admin.join("locked");
    let base = fixture.base.clone();
    let target = ResidueTarget::new(&base).at(&path).from_base(&fixture.head);

    fs::write(&locked, b"initializing\n").expect("plant the add's own marker");
    let observing = super::fixture::observe_marker_read_attempts(Box::new(|_| {}));
    let answer = classify_object_residue(site, &target).expect("the classifier answers");
    assert_eq!(
        (answer, observing.count()),
        (ObjectResidue::Internal, 1),
        "a readable `initializing` marker is the unpopulated class, read in one attempt"
    );
    drop(observing);

    fs::remove_file(&locked).expect("release the marker");
    let observing = super::fixture::observe_marker_read_attempts(Box::new(|_| {}));
    let answer = classify_object_residue(site, &target).expect("the classifier answers");
    assert_eq!(
        (answer, observing.count()),
        (ObjectResidue::After, 1),
        "an absent marker is the populated class, read in one attempt"
    );
}

/// The Windows half of `expected_failures_refusals[0]`: a **junction** is a
/// reparse point that is not a symbolic link, so a refusal written against
/// `FileType::is_symlink` alone would pass every Linux test and refuse
/// nothing an operator can actually build with `mklink /J`.
#[cfg(windows)]
#[test]
fn a_junction_below_the_private_root_refuses_the_execution_root() {
    let fixture = Fixture::new("junction-chain");
    let workspaces = fixture
        .private
        .canonicalize()
        .expect("canonical")
        .join("workspaces");
    let elsewhere = fixture.root.join("elsewhere");
    fs::create_dir_all(&elsewhere).expect("target directory");
    let made = Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&workspaces)
        .arg(&elsewhere)
        .output()
        .expect("run mklink");
    assert!(
        made.status.success(),
        "the fixture must really create a junction: {}",
        String::from_utf8_lossy(&made.stderr)
    );

    // The premise this test exists to hold: a junction is *not* what
    // `FileType::is_symlink` is about on every reparse tag, so the check
    // has to read the attribute.
    let metadata = fs::symlink_metadata(&workspaces).expect("junction metadata");
    assert!(
        is_reparse_point(&metadata),
        "the detector must see a junction as a reparse point"
    );

    let error = fixture
        .manager
        .create_execution_root(&mut NoHooks)
        .expect_err("a junction on the chain refuses");
    let message = refusal_of(&error);
    assert!(
        message.contains("symlink or reparse point"),
        "the refusal must name its reason: {message}"
    );
    assert!(!fixture.manager.execution_root().exists());
}

/// A directory reparse point at `link` naming `target`, on either platform.
///
/// A POSIX symlink and a Windows **junction** are the two shapes
/// `expected_failures_refusals[0]` names ("symlink/junction on the chain"),
/// and they are the two an operator can actually build: a Windows
/// *symbolic* link needs a privilege the guest's test user does not have,
/// while `mklink /J` needs none.
fn plant_directory_link(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).expect("plant the symlink");
    #[cfg(windows)]
    {
        let made = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .expect("run mklink");
        assert!(
            made.status.success(),
            "the fixture must really create a junction: {}",
            String::from_utf8_lossy(&made.stderr)
        );
    }
    let metadata = fs::symlink_metadata(link).expect("link metadata");
    // The premise, asserted rather than assumed — and it is exactly the
    // difference between the two calls this test exists to keep apart.
    assert!(
        is_reparse_point(&metadata),
        "the fixture must really be a reparse point"
    );
    assert!(
        fs::metadata(link).expect("target metadata").is_dir(),
        "and it must resolve to a real directory, or a check that followed \
             it would refuse for the wrong reason"
    );
}

/// Turn `path`, an empty directory, into a reparse point whose tag is no name
/// surrogate.
///
/// The tag stands for every tag that is not a name surrogate, such as dedup
/// or cloud files, which `FileType::is_symlink` answers false for exactly as
/// it does here. Microsoft's own tags of that kind need a privilege or an
/// installed feature to set. A tag outside Microsoft's range, carried with a
/// GUID, needs neither: the filesystem accepts it from any user with write
/// access to an empty directory they own, and stores it as a real reparse
/// point.
#[cfg(windows)]
fn plant_foreign_reparse_point(path: &Path) {
    use std::os::windows::fs::OpenOptionsExt as _;
    use std::os::windows::io::AsRawHandle as _;

    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;

    // `FSCTL_SET_REPARSE_POINT`. Declared here because the `windows-sys`
    // feature that exports it, `Win32_System_Ioctl`, is not enabled in the
    // manifest.
    const FSCTL_SET_REPARSE_POINT: u32 = 0x0009_00A4;
    // The top bit is clear, so this is not a Microsoft tag; bit 29, the
    // name-surrogate bit, is clear too; and bits 16 to 27, which are
    // reserved, are zero.
    const TAG: u32 = 0x0000_5550;
    // Any GUID that is not all zero.
    const GUID: [u8; 16] = *b"upstroke-foreign";
    const DATA: [u8; 8] = *b"no-alias";

    let directory = fs::OpenOptions::new()
        .write(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .unwrap_or_else(|error| panic!("open {} to tag it: {error}", path.display()));

    // `REPARSE_GUID_DATA_BUFFER`, laid out by hand in native byte order: the
    // tag, the length of the data alone, two reserved zero bytes, the GUID,
    // then the data.
    let mut buffer = Vec::with_capacity(4 + 2 + 2 + GUID.len() + DATA.len());
    buffer.extend_from_slice(&TAG.to_ne_bytes());
    buffer.extend_from_slice(
        &u16::try_from(DATA.len())
            .expect("eight bytes of data")
            .to_ne_bytes(),
    );
    buffer.extend_from_slice(&[0, 0]);
    buffer.extend_from_slice(&GUID);
    buffer.extend_from_slice(&DATA);
    let length = u32::try_from(buffer.len()).expect("a small buffer");
    let mut returned: u32 = 0;

    // SAFETY: `directory` is open for the duration of the call, so its handle
    // is valid. `buffer` is initialised and `length` is its whole length, which
    // is all the call reads. The output buffer is null with a length of zero,
    // which this control code allows because it returns no data. `returned` is
    // a live `u32` the call may write the byte count to. The `OVERLAPPED`
    // pointer is null, which is right because the handle was not opened with
    // `FILE_FLAG_OVERLAPPED`, so the call completes before it returns.
    let set = unsafe {
        DeviceIoControl(
            directory.as_raw_handle(),
            FSCTL_SET_REPARSE_POINT,
            buffer.as_ptr().cast(),
            length,
            std::ptr::null_mut(),
            0,
            &raw mut returned,
            std::ptr::null_mut(),
        )
    };
    assert_ne!(
        set,
        0,
        "set a foreign reparse tag on {}: {}",
        path.display(),
        std::io::Error::last_os_error()
    );
}

/// `PR5-R2-WIN-NON-SURROGATE-REPARSE`. The Windows half of
/// [`is_reparse_point`] reads `FILE_ATTRIBUTE_REPARSE_POINT` because
/// `FileType::is_symlink` answers true only for name-surrogate tags. Every
/// other Windows fixture plants a junction, which is a name surrogate, so
/// reading `is_symlink` in place of the raw attribute survives every one of
/// them. A tag that is no name surrogate does not, on the chain or at the
/// leaf.
#[cfg(windows)]
#[test]
fn a_reparse_point_that_is_no_name_surrogate_is_refused_on_the_chain_and_at_the_leaf() {
    // The chain: the first component below the private root, as
    // `a_junction_below_the_private_root_refuses_the_execution_root` names it.
    let fixture = Fixture::new("foreign-tag-chain");
    let workspaces = fixture
        .private
        .canonicalize()
        .expect("the chain: canonical private root")
        .join("workspaces");
    fs::create_dir(&workspaces).expect("the chain: an empty directory to tag");
    plant_foreign_reparse_point(&workspaces);
    let file_type = fs::symlink_metadata(&workspaces)
        .expect("the chain: the tagged directory's own metadata")
        .file_type();
    assert!(
        file_type.is_dir(),
        "the chain: premise: the tagged entry is a directory: {file_type:?}"
    );
    assert!(
        !file_type.is_symlink(),
        "the chain: premise: unlike a junction, std does not call it a symlink: {file_type:?}"
    );
    let error = fixture
        .manager
        .create_execution_root(&mut NoHooks)
        .expect_err("the chain: a reparse point on the chain refuses");
    let message = refusal_of(&error);
    assert!(
        message.contains("symlink or reparse point"),
        "the chain: the refusal must name its reason: {message}"
    );
    fs::remove_dir(&workspaces).expect("the chain: remove the tagged directory");

    // The leaf: the private root `derive` is handed is itself the tagged
    // directory.
    let fixture = Fixture::new("foreign-tag-leaf");
    let tagged = fixture.root.join("private-tagged");
    fs::create_dir(&tagged).expect("the leaf: an empty directory to tag");
    plant_foreign_reparse_point(&tagged);
    let file_type = fs::symlink_metadata(&tagged)
        .expect("the leaf: the tagged directory's own metadata")
        .file_type();
    assert!(
        file_type.is_dir(),
        "the leaf: premise: the tagged entry is a directory: {file_type:?}"
    );
    assert!(
        !file_type.is_symlink(),
        "the leaf: premise: unlike a junction, std does not call it a symlink: {file_type:?}"
    );
    let error = WorkspaceManager::derive(
        &fixture.base,
        &tagged,
        "01KZSWEEP00000000000000009",
        "inc-1",
    )
    .expect_err("the leaf: a private root that is a reparse point refuses");
    let message = refusal_of(&error);
    assert!(
        message.contains("not a real directory"),
        "the leaf: the refusal must name its reason: {message}"
    );
    fs::remove_dir(&tagged).expect("the leaf: remove the tagged directory");
}

/// The **leaf** of the managed base and of the private root is a chain
/// component too.
///
/// `execution_root` is "created only when the managed base is a real
/// directory with **no symlink/reparse point on the chain**", and
/// `refuse_unreal_directory` is the only check either leaf gets:
/// `reparse_point_below` walks the components *under* its anchor, and
/// `canonical_prefix` resolves a link rather than refusing it. So a leaf
/// that is a link to a real directory reaches every effect unless this
/// function reads the link itself.
///
/// `PR5-CORRECTNESS-003`: the existing coverage planted its link *below*
/// the private root, where `refuse_reparse_points` catches it, so
/// `fs::symlink_metadata` -> `fs::metadata` here survived the whole suite.
///
/// All three call sites, because the class is the call and not the
/// argument: `derive`'s base, `derive`'s private root, and `revalidate`'s
/// base — the last reached by replacing an already-derived base with a link
/// to itself, which is the sequence "every create/reclaim/delete
/// revalidates" exists for.
#[test]
fn a_managed_base_or_private_root_that_is_itself_a_link_refuses_before_any_effect() {
    let mut refused = Vec::new();

    // (1) derive's base.
    let fixture = Fixture::new("leaf-link-base");
    let real = fixture.base.canonicalize().expect("canonical base");
    let link = fixture.root.join("base-link");
    plant_directory_link(&real, &link);
    let error = WorkspaceManager::derive(
        &link,
        &fixture.private,
        "01KZSWEEP00000000000000009",
        "inc-1",
    )
    .expect_err("a managed base that is a link refuses");
    refused.push(("derive/base", refusal_of(&error)));

    // (2) derive's private root.
    let fixture = Fixture::new("leaf-link-private");
    let real = fixture.private.canonicalize().expect("canonical private");
    let link = fixture.root.join("private-link");
    plant_directory_link(&real, &link);
    let error =
        WorkspaceManager::derive(&fixture.base, &link, "01KZSWEEP00000000000000009", "inc-1")
            .expect_err("a private root that is a link refuses");
    refused.push(("derive/private-root", refusal_of(&error)));

    // (3) revalidate's base — the link arrives *after* derive succeeded.
    let fixture = Fixture::created("leaf-link-revalidate");
    let base = fixture.manager.base().to_path_buf();
    let moved = fixture.root.join("moved-away");
    fs::rename(&base, &moved).expect("move the real repository aside");
    plant_directory_link(&moved, &base);
    let error = fixture
        .manager
        .revalidate()
        .expect_err("a base that became a link refuses on revalidation");
    refused.push(("revalidate/base", refusal_of(&error)));
    // And the refusal reaches the primitives, not merely the private check.
    let slot = fixture.task("alpha", 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &slot)
        .expect_err("and every primitive revalidates first");

    assert_eq!(refused.len(), 3, "three call sites, each driven");
    for (site, message) in &refused {
        assert!(
            message.contains("not a real directory"),
            "{site}: the refusal must name its reason: {message}"
        );
    }
    // Distinct paths named, so one refusal cannot stand in for three.
    let named: std::collections::BTreeSet<&str> = refused.iter().map(|(site, _)| *site).collect();
    assert_eq!(named.len(), 3, "three distinct call sites: {named:?}");
}

/// `execution_root`: "every create/reclaim/delete revalidates". The walk
/// pushed the first child before its first `symlink_metadata`, so the private
/// root itself was never examined: renamed away after `derive` and replaced
/// by a link to an unrelated directory, every component under it was read
/// through the link and `create_execution_root` built the hierarchy under
/// the link's target. A symlink here, a junction on Windows.
#[test]
fn a_private_root_replaced_by_a_link_after_derive_refuses_every_revalidation() {
    let fixture = Fixture::new("anchor-link");
    let private = fixture.manager.private_root().to_path_buf();
    let elsewhere = fixture.root.join("elsewhere");
    fs::create_dir_all(&elsewhere).expect("the unrelated directory");
    let moved = fixture.root.join("private-moved");
    fs::rename(&private, &moved).expect("move the real private root aside");
    plant_directory_link(&elsewhere, &private);

    let error = fixture
        .manager
        .create_execution_root(&mut NoHooks)
        .expect_err("a private root that became a link refuses");
    let message = refusal_of(&error);
    assert!(
        message.contains("not a real directory"),
        "the refusal must name its reason: {message}"
    );
    assert!(
        !elsewhere.join("workspaces").exists() && !moved.join("workspaces").exists(),
        "and nothing is built under the link's target"
    );
}

/// The same exchange one level up: the private root is still a real
/// directory at its recorded path, but an ancestor is now a link, so the
/// recorded canonical root no longer resolves to itself. The anchored walk
/// never looks above the anchor; the canonical pin does.
#[test]
fn a_link_planted_above_the_private_root_after_derive_refuses_every_revalidation() {
    let fixture = Fixture::new("anchor-ancestor");
    let holder = fixture.root.join("holder");
    fs::create_dir_all(holder.join("private")).expect("the held private root");
    let manager = WorkspaceManager::derive(
        &fixture.base,
        &holder.join("private"),
        "01KZSWEEP00000000000000007",
        "inc-1",
    )
    .expect("derive under the holder");
    let moved = fixture.root.join("holder-moved");
    fs::rename(&holder, &moved).expect("move the holder aside");
    plant_directory_link(&moved, &holder);

    let error = manager
        .create_execution_root(&mut NoHooks)
        .expect_err("a link above the private root refuses");
    let message = refusal_of(&error);
    assert!(
        message.contains("symlink or reparse point"),
        "the refusal must name its reason: {message}"
    );
    assert!(
        !moved.join("private").join("workspaces").exists(),
        "and nothing is built through the link"
    );
}

/// A regular file where a directory of the chain should be is a broken
/// chain, reported where it stands and on every platform alike: the walk
/// reads the component's type rather than waiting for the `ENOTDIR` only
/// Unix raises one component later, and never walks past it. Walking past
/// handed the failure to the next effect, or to none: `remove_execution_root`
/// asks `exists()`, which folded the file into "nothing to remove" and
/// answered `Ok(false)` with no path named.
#[test]
fn a_regular_file_on_the_chain_is_reported_where_it_stands_and_never_as_nothing_to_remove() {
    let fixture = Fixture::new("file-on-chain");
    let file = fixture.manager.private_root().join("workspaces");
    fs::write(&file, "not a directory\n").expect("plant the file");

    let error = fixture
        .manager
        .revalidate()
        .expect_err("a file on the chain is a broken chain, not absence");
    assert!(
        matches!(
            &error,
            UpstrokeError::Io { path, source }
                if path == &file && source.kind() == std::io::ErrorKind::NotADirectory
        ),
        "the walk names the file itself, as not a directory: {error}"
    );
    fixture
        .manager
        .create_execution_root(&mut NoHooks)
        .expect_err("the create revalidates and refuses");
    fixture
        .manager
        .remove_execution_root(&mut NoHooks, RootRemoval::AtFinalization)
        .expect_err(
            "the removal revalidates and refuses rather than answering \"nothing to remove\"",
        );
}

/// `DESIGN.md` §15: every create, reclaim and delete revalidates inside its
/// effect funnel, after the before-hook and immediately before the effect. A
/// revalidation outside the funnel left a window: a `Before` hook — the seam
/// `a_registration_rebound_after_validation_keeps_its_admin_state` already
/// drives — that renamed the private root away and planted a link in its
/// place after the check had passed, and `create_dir_all` then built the
/// hierarchy under the link's target. The hook here does exactly that at the
/// create's `Before`, so the only check that can refuse is the one inside.
#[test]
fn a_private_root_exchanged_between_the_before_hook_and_the_effect_is_still_refused() {
    struct ExchangeAtBefore {
        private: PathBuf,
        moved: PathBuf,
        elsewhere: PathBuf,
    }

    impl EffectHooks for ExchangeAtBefore {
        fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
            if site == EffectSiteId::Worktree(WorktreeSite::CreateExecutionRoot)
                && phase == HookPhase::Before
            {
                fs::rename(&self.private, &self.moved).expect("move the real private root aside");
                plant_directory_link(&self.elsewhere, &self.private);
            }
            Injection::Proceed
        }

        fn refusal_cause(&self) -> Option<String> {
            None
        }
    }

    let fixture = Fixture::new("anchor-exchanged-in-funnel");
    let elsewhere = fixture.root.join("elsewhere");
    fs::create_dir_all(&elsewhere).expect("the unrelated directory");
    let mut hooks = ExchangeAtBefore {
        private: fixture.manager.private_root().to_path_buf(),
        moved: fixture.root.join("private-moved"),
        elsewhere: elsewhere.clone(),
    };

    let error = fixture
        .manager
        .create_execution_root(&mut hooks)
        .expect_err("the check inside the funnel sees the exchanged root");
    let message = refusal_of(&error);
    assert!(
        message.contains("not a real directory"),
        "the refusal must name its reason: {message}"
    );
    assert!(
        !elsewhere.join("workspaces").exists() && !hooks.moved.join("workspaces").exists(),
        "and nothing is built under the link's target or the moved root"
    );
}

/// `canonical_prefix` peels past **absence** only. A prefix the filesystem
/// refuses to resolve for any other reason is an error, not a component to
/// rejoin lexically: the peel used to discard every `canonicalize` failure,
/// so a link loop under the root produced a "canonical" path the filesystem
/// had never verified. Evaluated on the Unix legs; a loop needs a symbolic
/// link, which the Windows guest's test user cannot create.
#[cfg(unix)]
#[test]
fn canonical_prefix_propagates_a_resolution_failure_that_is_not_absence() {
    let tree = acquire(&std::env::temp_dir(), "canonical-loop").expect("acquire a scratch tree");
    let real = tree.path().canonicalize().expect("canonical scratch");
    let link = real.join("loop");
    std::os::unix::fs::symlink(&link, &link).expect("plant the loop");
    let below = link.join("child");
    let error = canonical_prefix(&below).expect_err("a link loop is not absence");
    assert!(
        matches!(
            &error,
            UpstrokeError::Io { path, source }
                if path == &below && source.kind() != std::io::ErrorKind::NotFound
        ),
        "the error names the path that could not be resolved and its reason: {error}"
    );
}

/// The in-funnel check walks down to the directory the effect acts in, not
/// only to the root. A non-recursive `remove_file` on `<root>/intents/<name>`
/// follows a link in its *parent*: an `intents/` exchanged at the `Before`
/// hook for a link to a victim directory holding a file of the same name
/// deleted the victim's file with every check passed. The write direction
/// and the `tasks/` direction are the two tests below.
#[test]
fn an_intents_directory_exchanged_at_the_before_hook_refuses_the_intent_removal() {
    let fixture = Fixture::created("intents-exchanged-remove");
    let slot = fixture.task("alpha", 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &slot)
        .expect("write the intent");
    let intent = fixture.manager.intent_path(&slot);
    let name = intent
        .file_name()
        .expect("an intent file name")
        .to_os_string();
    let victim = fixture.root.join("victim");
    fs::create_dir_all(&victim).expect("victim directory");
    let victim_file = victim.join(&name);
    fs::write(&victim_file, "not yours\n").expect("victim file");
    let intents = fixture.manager.execution_root().join("intents");
    let mut hooks = ExchangeAtBefore {
        site: slot.remove_intent_site(),
        original: intents.clone(),
        moved: fixture.root.join("intents-moved"),
        victim,
    };

    let error = fixture
        .manager
        .remove_intent(&mut hooks, &slot)
        .expect_err("the check inside the funnel sees the exchanged intents directory");
    let message = refusal_of(&error);
    assert!(
        message.contains("symlink or reparse point")
            && message.contains(&intents.display().to_string()),
        "the refusal must name its reason and the substituted component: {message}"
    );
    assert!(victim_file.exists(), "the victim's file is untouched");
    assert!(
        hooks.moved.join(&name).exists(),
        "and the real intent is still where the hook moved it"
    );
}

/// The write direction: `write_intent` stages and renames inside `intents/`,
/// so an exchanged `intents/` would put the record, and its staging file, in
/// the victim directory.
#[test]
fn an_intents_directory_exchanged_at_the_before_hook_refuses_the_intent_write() {
    let fixture = Fixture::created("intents-exchanged-write");
    let slot = fixture.task("beta", 1);
    let victim = fixture.root.join("victim");
    fs::create_dir_all(&victim).expect("victim directory");
    let intents = fixture.manager.execution_root().join("intents");
    let mut hooks = ExchangeAtBefore {
        site: slot.write_intent_site(),
        original: intents.clone(),
        moved: fixture.root.join("intents-moved"),
        victim: victim.clone(),
    };

    let error = fixture
        .manager
        .write_intent(&mut hooks, &slot)
        .expect_err("the check inside the funnel sees the exchanged intents directory");
    let message = refusal_of(&error);
    assert!(
        message.contains("symlink or reparse point")
            && message.contains(&intents.display().to_string()),
        "the refusal must name its reason and the substituted component: {message}"
    );
    assert_eq!(
        fs::read_dir(&victim).expect("victim listing").count(),
        0,
        "nothing was staged or written in the victim directory"
    );
}

/// The `tasks/` direction: `add_worktree` creates the slot's parent and runs
/// `git worktree add` at the slot path, so an exchanged `tasks/` would put a
/// checkout in the victim directory.
#[test]
fn a_tasks_directory_exchanged_at_the_before_hook_refuses_the_worktree_add() {
    let fixture = Fixture::created("tasks-exchanged-add");
    let slot = fixture.task("gamma", 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &slot)
        .expect("write the intent");
    let victim = fixture.root.join("victim");
    fs::create_dir_all(&victim).expect("victim directory");
    let tasks = fixture.manager.execution_root().join("tasks");
    let mut hooks = ExchangeAtBefore {
        site: slot.add_site(),
        original: tasks.clone(),
        moved: fixture.root.join("tasks-moved"),
        victim: victim.clone(),
    };

    let error = fixture
        .manager
        .add_worktree(&mut hooks, &slot, &fixture.head)
        .expect_err("the check inside the funnel sees the exchanged tasks directory");
    let message = refusal_of(&error);
    assert!(
        message.contains("symlink or reparse point")
            && message.contains(&tasks.display().to_string()),
        "the refusal must name its reason and the substituted component: {message}"
    );
    assert_eq!(
        fs::read_dir(&victim).expect("victim listing").count(),
        0,
        "no checkout was created in the victim directory"
    );
}

/// A `Before` hook that exchanges one directory under the execution root for
/// a link to `victim`, at one site.
struct ExchangeAtBefore {
    site: EffectSiteId,
    original: PathBuf,
    moved: PathBuf,
    victim: PathBuf,
}

impl EffectHooks for ExchangeAtBefore {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        if site == self.site && phase == HookPhase::Before {
            fs::rename(&self.original, &self.moved).expect("move the real directory aside");
            plant_directory_link(&self.victim, &self.original);
        }
        Injection::Proceed
    }

    fn refusal_cause(&self) -> Option<String> {
        None
    }
}

/// Every Git command runs with `core.hooksPath` at `<root>/hooks-none`, and
/// the in-funnel chain check walks the effect's target, not that path. A
/// `hooks-none` exchanged at the `Before` hook for a link to an outside
/// directory holding an executable `post-checkout` had `git worktree add`
/// run it. The Git runner now walks the hooks path immediately before every
/// command.
#[test]
fn a_hooks_path_exchanged_at_the_before_hook_refuses_the_worktree_add_and_runs_no_hook() {
    let fixture = Fixture::created("hooks-exchanged");
    let slot = fixture.task("delta", 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &slot)
        .expect("write the intent");
    let outside = fixture.root.join("outside-hooks");
    fs::create_dir_all(&outside).expect("outside hooks directory");
    let marker = fixture.root.join("hook-ran.marker");
    let script = outside.join("post-checkout");
    fs::write(&script, format!("#!/bin/sh\n: > '{}'\n", marker.display())).expect("hook script");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("executable hook");
    }
    let hooks_dir = fixture.manager.execution_root().join("hooks-none");
    let mut hooks = ExchangeAtBefore {
        site: slot.add_site(),
        original: hooks_dir.clone(),
        moved: fixture.root.join("hooks-moved"),
        victim: outside,
    };

    let error = fixture
        .manager
        .add_worktree(&mut hooks, &slot, &fixture.head)
        .expect_err("the Git runner sees the exchanged hooks path");
    let message = refusal_of(&error);
    assert!(
        message.contains("symlink or reparse point")
            && message.contains(&hooks_dir.display().to_string()),
        "the refusal must name its reason and the substituted component: {message}"
    );
    assert!(!marker.exists(), "the outside hook never ran");
    assert!(
        !fixture.manager.slot_path(&slot).exists(),
        "and no worktree was created"
    );
}

/// `write_intent` staged through a fixed name, `<intent>.tmp`, opened with
/// `File::create`, which follows a link planted there: the record went into
/// the victim file the link named, and the link was renamed into place as
/// the intent. The staging name is now unique per call and opened
/// `create_new`, so a planted name is never followed. A file link needs a
/// symlink, which the Windows guest's test user cannot create.
#[cfg(unix)]
#[test]
fn a_link_planted_at_the_old_staging_name_is_never_followed_by_the_intent_write() {
    let fixture = Fixture::created("staging-planted");
    let slot = fixture.task("epsilon", 1);
    let victim = fixture.root.join("victim.txt");
    fs::write(&victim, "victim bytes\n").expect("victim");
    let intent = fixture.manager.intent_path(&slot);
    let old_staging = intent.with_extension("tmp");
    std::os::unix::fs::symlink(&victim, &old_staging).expect("plant the link at the old name");

    fixture
        .manager
        .write_intent(&mut NoHooks, &slot)
        .expect("the write stages through its own unique name and lands");
    assert_eq!(
        fs::read(&victim).expect("victim"),
        b"victim bytes\n",
        "the victim is untouched"
    );
    let landed = fs::symlink_metadata(&intent).expect("the intent");
    assert!(
        landed.is_file() && landed.len() > 0,
        "the intent landed as a regular file with the record"
    );
    assert!(
        fs::symlink_metadata(&old_staging)
            .expect("the planted link")
            .file_type()
            .is_symlink(),
        "the planted link is still a link, and not what landed"
    );
}

/// A link planted at the intent's own name is a reparse point on a path the
/// write acts through (its rename target), and refuses like a link anywhere
/// else on the chain: the victim it named is untouched and nothing lands. A
/// file link needs a symlink, which the Windows guest's test user cannot
/// create.
#[cfg(unix)]
#[test]
fn a_link_planted_at_the_intent_name_refuses_the_intent_write() {
    let fixture = Fixture::created("intent-name-planted");
    let slot = fixture.task("eta", 1);
    let victim = fixture.root.join("victim.txt");
    fs::write(&victim, "victim bytes\n").expect("victim");
    let intent = fixture.manager.intent_path(&slot);
    std::os::unix::fs::symlink(&victim, &intent).expect("plant the link at the intent's name");

    let error = fixture
        .manager
        .write_intent(&mut NoHooks, &slot)
        .expect_err("a link at the intent's name refuses the write");
    let message = refusal_of(&error);
    assert!(
        message.contains("symlink or reparse point")
            && message.contains(&intent.display().to_string()),
        "the refusal must name its reason and the link: {message}"
    );
    assert_eq!(
        fs::read(&victim).expect("victim"),
        b"victim bytes\n",
        "the victim is untouched"
    );
    assert!(
        fs::symlink_metadata(&intent)
            .expect("the link")
            .file_type()
            .is_symlink(),
        "and the planted link is still a link: nothing landed"
    );
}

/// The durable-intent precondition sat before the funnel, so an intent
/// removed at the `Before` hook still yielded a worktree, one that
/// `reclaim_intents` could never find. The check now runs inside the funnel
/// after the hook, and afterwards `intents()` and `reclaim_intents` agree
/// that there is nothing.
#[test]
fn an_intent_removed_at_the_before_hook_refuses_the_worktree_add() {
    struct RemoveIntentAtBefore {
        site: EffectSiteId,
        intent: PathBuf,
    }

    impl EffectHooks for RemoveIntentAtBefore {
        fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
            if site == self.site && phase == HookPhase::Before {
                fs::remove_file(&self.intent).expect("remove the intent");
            }
            Injection::Proceed
        }

        fn refusal_cause(&self) -> Option<String> {
            None
        }
    }

    let fixture = Fixture::created("intent-removed-in-hook");
    let slot = fixture.task("zeta", 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &slot)
        .expect("write the intent");
    let mut hooks = RemoveIntentAtBefore {
        site: slot.add_site(),
        intent: fixture.manager.intent_path(&slot),
    };

    let error = fixture
        .manager
        .add_worktree(&mut hooks, &slot, &fixture.head)
        .expect_err("the check inside the funnel sees the removed intent");
    let message = refusal_of(&error);
    assert!(
        message.contains("durable intent"),
        "the refusal must name its reason: {message}"
    );
    assert!(
        !fixture.manager.slot_path(&slot).exists(),
        "and no worktree was created"
    );
    let recorded = fixture.manager.intents().expect("intents").len();
    let reclaimed = fixture
        .manager
        .reclaim_intents(&mut NoHooks)
        .expect("reclaim")
        .slots
        .len();
    assert_eq!(
        (recorded, reclaimed),
        (0, 0),
        "nothing is recorded and nothing is reclaimed, so the two agree"
    );
}

/// One substitution per path the table names for a primitive: a `Before`
/// hook exchanges the path for a link to an outside victim, the primitive
/// must refuse naming the substituted component, and the victim must be
/// untouched. Generated from `every_primitive` and `acted_through_paths`, so
/// every path the table names is driven; the case count is pinned as a
/// regression pin on the table's own size — a path dropped from the table
/// is a case that stops being generated and a number that stops matching —
/// and it is not a proof that the table is complete, which it is not (see
/// `ActedThrough`). A file link needs a symlink, which the Windows guest's
/// test user cannot create, so the file-leaf cases run on the Unix legs and
/// are counted as skipped on Windows.
#[test]
fn every_path_a_primitive_acts_through_refuses_a_link_planted_at_the_before_hook() {
    let mut driven = 0_usize;
    let mut skipped = 0_usize;
    let mut driven_primitives = BTreeSet::new();
    for primitive in every_primitive() {
        let count = SubstitutionCase::new(primitive).paths().len();
        assert!(count > 0, "{primitive:?} acts through nothing?");
        for index in 0..count {
            let case = SubstitutionCase::new(primitive);
            let (_, target, leaf) = case.paths()[index].clone();
            let existing_kind = fs::symlink_metadata(&target).ok().map(|m| m.file_type());
            let file_link = leaf == Leaf::Entry && existing_kind.is_some_and(|k| k.is_file());
            if file_link && cfg!(windows) {
                skipped += 1;
                continue;
            }
            let victim = case.fixture.root.join(format!("victim-{index}"));
            let mut hooks = SubstituteAtBefore {
                site: case.site,
                target: target.clone(),
                moved: target.with_extension("moved-away"),
                victim: victim.clone(),
                file_link,
            };
            // The victim carries a sentinel, and a copy of whatever the
            // primitive would have found through the link (the intent, the
            // registration's `gitdir` and `locked`), so a walk that followed
            // the link would find a plausible tree, not an empty one.
            if file_link {
                fs::write(&victim, b"victim bytes\n").expect("victim file");
            } else {
                fs::create_dir_all(&victim).expect("victim directory");
                fs::write(victim.join("sentinel.txt"), b"sentinel\n").expect("sentinel");
                if existing_kind.is_some_and(|k| k.is_dir()) {
                    copy_files_shallow(&target, &victim);
                }
            }
            let before = snapshot(&victim);

            let error = case.run(&mut hooks).expect_err(&format!(
                "{primitive:?} through a link at {} must refuse",
                target.display()
            ));
            let message = refusal_of(&error);
            assert!(
                message.contains("symlink or reparse point")
                    && message.contains(&target.display().to_string()),
                "{primitive:?}: the refusal must name its reason and the substituted \
                 component {}: {message}",
                target.display()
            );
            assert_eq!(
                snapshot(&victim),
                before,
                "{primitive:?}: the victim behind {} is untouched",
                target.display()
            );
            driven += 1;
            driven_primitives.insert(format!("{primitive:?}"));
        }
    }
    assert_eq!(
        driven_primitives.len(),
        every_primitive().len(),
        "every primitive was driven: {driven_primitives:?}"
    );
    // The pinned count: the table's paths, resolved. Scaffolding is five
    // paths and Registration three, so the sixteen primitives resolve to
    // twelve root cases, four intent, five add, ten Git working directory,
    // five removal, two commit-tree and three ref cases.
    let expected_total = 41;
    assert_eq!(
        driven + skipped,
        expected_total,
        "the table generated {driven} driven and {skipped} skipped cases; a path added to or \
         dropped from `Primitive::acted_through` changes this number"
    );
    if cfg!(unix) {
        assert_eq!(skipped, 0, "every case runs on Unix");
    }
}

/// A `Before` hook that exchanges `target` for a link to `victim`: a
/// directory link (a junction on Windows), or a file symlink on Unix.
struct SubstituteAtBefore {
    site: EffectSiteId,
    target: PathBuf,
    moved: PathBuf,
    victim: PathBuf,
    file_link: bool,
}

impl EffectHooks for SubstituteAtBefore {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        if site == self.site && phase == HookPhase::Before {
            if fs::symlink_metadata(&self.target).is_ok() {
                fs::rename(&self.target, &self.moved).expect("move the real path aside");
            } else if let Some(parent) = self.target.parent() {
                fs::create_dir_all(parent).expect("the substituted path's parent");
            }
            if self.file_link {
                #[cfg(unix)]
                std::os::unix::fs::symlink(&self.victim, &self.target)
                    .expect("plant the file link");
                #[cfg(windows)]
                panic!("file-link cases are skipped on Windows");
            } else {
                plant_directory_link(&self.victim, &self.target);
            }
        }
        Injection::Proceed
    }

    fn refusal_cause(&self) -> Option<String> {
        None
    }
}

/// The regular files directly inside `from`, copied into `into`.
fn copy_files_shallow(from: &Path, into: &Path) {
    for entry in fs::read_dir(from).expect("list the moved directory") {
        let entry = entry.expect("entry");
        if entry.file_type().expect("type").is_file() {
            fs::copy(entry.path(), into.join(entry.file_name())).expect("copy into the victim");
        }
    }
}

/// The reviewer's P1 sequence, by name: the registration's admin directory
/// captured before the `Before` hook is exchanged for a link to a victim
/// holding copied `gitdir` and `locked` entries; `registration_still_names`
/// used to follow it and `remove_file(admin/locked)` deleted the victim's
/// file. The generated test above covers it too; this is the named witness.
#[test]
fn a_registration_admin_directory_exchanged_at_the_before_hook_refuses_the_worktree_removal() {
    let fixture = Fixture::created("admin-exchanged");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let path = fixture.manager.slot_path(&slot);
    let admin = fixture
        .manager
        .revalidate_removal(&path)
        .expect("registration")
        .expect("registered");
    fs::write(admin.join("locked"), b"do not remove\n").expect("the locked marker");
    let victim = fixture.root.join("victim-admin");
    fs::create_dir_all(&victim).expect("victim");
    copy_files_shallow(&admin, &victim);
    let before = snapshot(&victim);
    let mut hooks = SubstituteAtBefore {
        site: slot.remove_site(),
        target: admin.clone(),
        moved: admin.with_extension("moved-away"),
        victim: victim.clone(),
        file_link: false,
    };

    let error = fixture
        .manager
        .remove_worktree(&mut hooks, &slot)
        .expect_err("the walk sees the exchanged admin directory");
    let message = refusal_of(&error);
    assert!(
        message.contains("symlink or reparse point")
            && message.contains(&admin.display().to_string()),
        "the refusal must name its reason and the substituted component: {message}"
    );
    assert_eq!(
        snapshot(&victim),
        before,
        "the victim's `locked` and `gitdir` are untouched"
    );
    assert!(
        path.exists(),
        "and the checkout was not deleted either: every check runs first"
    );
}

// ---------------------------------------------------------------------------
// The other half of the table: Git's repository-discovery paths
// ---------------------------------------------------------------------------

/// The finding's own sequence, executed: `create_ref_zero_old` prechecks
/// against the managed base, its `Before` hook renames `<base>/.git` away and
/// plants `<base>/.git -> <victim>/.git`, the in-funnel walk passes — the base
/// is still a real directory and `hooks-none` is untouched — and
/// `git update-ref` follows the link, creates the ref in the victim and
/// returns success with the managed repository unchanged.
///
/// **This asserts the boundary, not a repair.** It is the measurement behind
/// [`GitWorkingDirectory`]'s trust-boundary statement, and it holds on the
/// code before this pull request exactly as it does after: the walk does not
/// cover `<base>/.git` and this pull request does not make it. The day a
/// change closes the redirect is the day this test fails and the statement on
/// [`GitWorkingDirectory`] stops being true; both move together.
#[test]
#[cfg(unix)]
fn the_ref_funnel_follows_a_git_discovery_link_planted_at_the_before_hook() {
    let fixture = Fixture::created("discovery-redirect");
    let victim = victim_clone(&fixture, "victim-repo");
    let refname = "refs/upstroke/test/redirect".to_owned();
    let dot_git = fixture.base.join(".git");
    let moved = fixture.base.join(".git.moved-away");
    let mut hooks = SubstituteAtBefore {
        site: EffectSiteId::Ref(RefSite::CreateCandidates),
        target: dot_git.clone(),
        moved: moved.clone(),
        victim: victim.join(".git"),
        file_link: false,
    };

    fixture
        .manager
        .create_ref_zero_old(
            &mut hooks,
            RefSite::CreateCandidates,
            &refname,
            &fixture.head,
        )
        .expect("the walk passes: the base is a real directory and hooks-none is untouched");

    // Restore the managed repository to ask it where the ref went.
    fs::remove_file(&dot_git).expect("the planted link");
    fs::rename(&moved, &dot_git).expect("the real git directory back");
    let in_base = git_out(
        &fixture.base,
        &["rev-parse", "--verify", "--quiet", &refname],
    );
    let in_victim = git_out(&victim, &["rev-parse", "--verify", "--quiet", &refname]);
    assert!(
        !in_base.status.success(),
        "the ref must be absent from the managed repository: {}",
        String::from_utf8_lossy(&in_base.stdout).trim()
    );
    assert_eq!(
        String::from_utf8_lossy(&in_victim.stdout).trim(),
        fixture.head,
        "and present in the repository the planted link named"
    );
}

/// A `Before` hook that leaves `target` a directory with no repository in it:
/// `.git` renamed aside where there was one, and [`NOT_A_REPOSITORY`] written
/// in its place.
struct PoisonAtBefore {
    site: EffectSiteId,
    target: PathBuf,
}

impl EffectHooks for PoisonAtBefore {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        if site == self.site && phase == HookPhase::Before {
            let dot_git = self.target.join(".git");
            if fs::symlink_metadata(&dot_git).is_ok() {
                fs::rename(&dot_git, self.target.join(".git.moved-away"))
                    .expect("move the real git directory aside");
            }
            fs::write(&dot_git, NOT_A_REPOSITORY).expect("plant a non-repository");
        }
        Injection::Proceed
    }

    fn refusal_cause(&self) -> Option<String> {
        None
    }
}

/// The reviewer's P2 sequence for the add, by name: `intents/` exchanged for
/// a link to a victim holding a same-named intent file, through which the
/// add's metadata read used to authorise a worktree whose intent lived
/// outside the root.
#[test]
fn an_intents_directory_exchanged_at_the_before_hook_refuses_the_worktree_add() {
    let fixture = Fixture::created("intents-exchanged-add");
    let slot = fixture.task("beta", 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &slot)
        .expect("write the intent");
    let intents = fixture.manager.execution_root().join("intents");
    let victim = fixture.root.join("victim-intents");
    fs::create_dir_all(&victim).expect("victim");
    copy_files_shallow(&intents, &victim);
    let before = snapshot(&victim);
    let mut hooks = SubstituteAtBefore {
        site: slot.add_site(),
        target: intents.clone(),
        moved: intents.with_extension("moved-away"),
        victim: victim.clone(),
        file_link: false,
    };

    let error = fixture
        .manager
        .add_worktree(&mut hooks, &slot, &fixture.head)
        .expect_err("the walk sees the exchanged intents directory");
    let message = refusal_of(&error);
    assert!(
        message.contains("symlink or reparse point")
            && message.contains(&intents.display().to_string()),
        "the refusal must name its reason and the substituted component: {message}"
    );
    assert_eq!(snapshot(&victim), before, "the victim is untouched");
    assert!(
        !fixture.manager.slot_path(&slot).exists(),
        "and no worktree was created"
    );
}

/// The §8 staging protocol's recovery rule: a staging file is never an
/// intent, and no filename proves who wrote a file. An orphan a crash left
/// behind used to fail `intents()` forever, which blocked every reclaim;
/// `intents()` ignores it, `reclaim_intents` reports it on its outcome and
/// leaves it in place, and a retry of the write lands beside it. The orphan
/// has the exact shape `write_intent` produces, a real ULID included.
#[test]
fn a_staging_orphan_is_ignored_by_intents_reported_by_reclaim_and_never_removed() {
    let fixture = Fixture::created("staging-orphan");
    let slot = fixture.task("alpha", 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &slot)
        .expect("a real intent");
    let intents = fixture.manager.execution_root().join("intents");
    let orphan = intents.join(format!(".stage-task-{}.tmp", crate::ulid::ulid()));
    fs::write(&orphan, b"{\"half\":").expect("plant the orphan");

    assert_eq!(
        fixture
            .manager
            .intents()
            .expect("intents ignore the orphan"),
        vec![slot.clone()],
        "the real intent is listed and the orphan is not"
    );
    let reclaimed = fixture
        .manager
        .reclaim_intents(&mut NoHooks)
        .expect("reclaim reports the orphan and removes the rest");
    assert_eq!(reclaimed.slots, vec![slot.clone()]);
    assert_eq!(
        reclaimed.staging_leftovers,
        vec![orphan.clone()],
        "the orphan is reported on the outcome"
    );
    assert!(
        orphan.exists(),
        "and left where it was: no filename proves who wrote it"
    );
    fixture
        .manager
        .write_intent(&mut NoHooks, &slot)
        .expect("a retry of the write lands beside it");
    assert!(fixture.manager.intent_path(&slot).is_file());
    assert!(orphan.exists(), "the retry staged under its own fresh name");
}

/// `hooks-none` must be empty, not only a real link-free directory: a hook
/// written into it runs under every Git command. A `Before` hook writes an
/// executable `post-checkout` into the existing directory; the add refuses
/// naming the entry, and the hook never runs.
#[test]
fn a_hook_written_into_hooks_none_at_the_before_hook_refuses_the_worktree_add_and_never_runs() {
    struct WriteHookAtBefore {
        site: EffectSiteId,
        script: PathBuf,
        marker: PathBuf,
    }

    impl EffectHooks for WriteHookAtBefore {
        fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
            if site == self.site && phase == HookPhase::Before {
                fs::write(
                    &self.script,
                    format!("#!/bin/sh\n: > '{}'\n", self.marker.display()),
                )
                .expect("write the hook");
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt as _;
                    fs::set_permissions(&self.script, fs::Permissions::from_mode(0o755))
                        .expect("executable hook");
                }
            }
            Injection::Proceed
        }

        fn refusal_cause(&self) -> Option<String> {
            None
        }
    }

    let fixture = Fixture::created("hooks-none-written");
    let slot = fixture.task("theta", 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &slot)
        .expect("write the intent");
    let hooks_dir = fixture.manager.execution_root().join("hooks-none");
    let marker = fixture.root.join("hook-ran.marker");
    let mut hooks = WriteHookAtBefore {
        site: slot.add_site(),
        script: hooks_dir.join("post-checkout"),
        marker: marker.clone(),
    };

    let error = fixture
        .manager
        .add_worktree(&mut hooks, &slot, &fixture.head)
        .expect_err("a hooks path that holds a hook refuses");
    let message = refusal_of(&error);
    assert!(
        message.contains("hook-free") && message.contains("post-checkout"),
        "the refusal must name its reason and the entry: {message}"
    );
    assert!(!marker.exists(), "the hook never ran");
    assert!(
        !fixture.manager.slot_path(&slot).exists(),
        "and no worktree was created"
    );
}

/// `NotFound` from `canonicalize` does not say a component is absent: a link
/// that exists with an absent target answers the same, and the peel used to
/// walk past it and reconstruct the path through a link that is there. The
/// link is read without following, and refuses as a reparse point on the
/// chain. A dangling link needs a symlink, which the Windows guest's test
/// user cannot create.
#[cfg(unix)]
#[test]
fn canonical_prefix_refuses_a_dangling_link_rather_than_peeling_past_it() {
    let tree =
        acquire(&std::env::temp_dir(), "canonical-dangling").expect("acquire a scratch tree");
    let real = strip_verbatim(tree.path().canonicalize().expect("canonical scratch"));
    let link = real.join("link");
    std::os::unix::fs::symlink(real.join("missing"), &link).expect("plant the dangling link");
    let error = canonical_prefix(&link.join("child"))
        .expect_err("a dangling link on the chain is a reparse point, not absence");
    let message = refusal_of(&error);
    assert!(
        message.contains("symlink or reparse point")
            && message.contains(&link.display().to_string()),
        "the refusal must name its reason and the link: {message}"
    );
}

/// Only the exact shape `write_intent` produces is a staging file. A name
/// that merely resembles one is nobody's to hide or delete: `intents()`
/// reports it as the malformed file it is, and `reclaim_intents` leaves it
/// where it is.
#[test]
fn a_name_that_merely_resembles_a_staging_file_is_neither_hidden_nor_removed() {
    let fixture = Fixture::created("staging-lookalike");
    let intents = fixture.manager.execution_root().join("intents");
    let lookalike = intents.join(".stage-report.tmp");
    fs::write(&lookalike, b"someone's report\n").expect("plant the lookalike");

    let listed = fixture
        .manager
        .intents()
        .expect_err("a malformed name in the intent directory is reported");
    assert!(
        refusal_of(&listed).contains("unexpected file"),
        "reported as the malformed file it is: {listed}"
    );
    fixture
        .manager
        .reclaim_intents(&mut NoHooks)
        .expect_err("reclaim stops at the malformed name too");
    assert_eq!(
        fs::read(&lookalike).expect("the lookalike"),
        b"someone's report\n",
        "and it is untouched"
    );
}

/// An orphan of each kind is reported and left in place, whatever its
/// spelling within the generator's range, and no removal site fires for it:
/// deleting it would be cleanup that infers ownership from a filename (§8).
#[test]
fn a_staging_orphan_of_each_kind_is_reported_and_no_removal_site_fires() {
    let fixture = Fixture::created("staging-orphan-kinds");
    let intents = fixture.manager.execution_root().join("intents");
    let mut orphans = Vec::new();
    for kind in ["task", "staging", "snapshot"] {
        let orphan = intents.join(format!(".stage-{kind}-{}.tmp", crate::ulid::ulid()));
        fs::write(&orphan, b"{").expect("plant the orphan");
        orphans.push(orphan);
    }
    orphans.sort();
    let (mut hooks, shared) = harness();

    let reclaimed = fixture
        .manager
        .reclaim_intents(&mut hooks)
        .expect("reclaim reports every orphan");
    assert!(
        reclaimed.slots.is_empty(),
        "no intent was recorded, so none is reclaimed"
    );
    assert_eq!(
        reclaimed.staging_leftovers, orphans,
        "every orphan is reported, in order"
    );
    for orphan in &orphans {
        assert!(orphan.exists(), "{} is still there", orphan.display());
    }
    let observed = shared.lock().expect("harness").coverage().to_vec();
    for site in [
        EffectSiteId::Worktree(WorktreeSite::RemoveIntent),
        EffectSiteId::Worktree(WorktreeSite::RemoveStagingIntent),
        EffectSiteId::Snapshot(SnapshotSite::RemoveIntent),
    ] {
        assert!(
            !observed.iter().any(|seen| seen.site == site),
            "no removal ran under {site} for a leftover nobody can prove they own: {observed:?}"
        );
    }
}

/// `commit_parent` and `commit_tree_sha` used to fold every failure of the
/// command into `None` through `git_ok(..).ok()`, a containment refusal
/// included: an entry appearing in `hooks-none` between the gate's own
/// `worktree list` and the lookup's `rev-parse` made the per-command check
/// refuse, and `.ok()` turned that refusal into "not a commit". The gate
/// reads the hooks path through the same runner, so from the public methods
/// it refuses first; the lookup itself is driven here directly, as the
/// second command in that sequence. Only Git's own quiet "no such object"
/// (exit status 1, nothing on stderr) is `None`; a refusal and a Git failure
/// that speaks both propagate.
#[test]
fn a_hook_planted_in_hooks_none_makes_the_object_lookups_refuse_rather_than_answer_none() {
    let fixture = Fixture::created("lookup-refuses");
    let lookup = |spec: String| {
        [
            OsString::from("rev-parse"),
            OsString::from("--verify"),
            OsString::from("--quiet"),
            OsString::from(spec),
        ]
    };

    // A Git failure that speaks is an error, not absence: peeling a tree to
    // a commit exits 1 with a message.
    let spoken = fixture
        .manager
        .quiet_object_lookup(&lookup(format!("{}^{{tree}}^{{commit}}", fixture.head)))
        .expect_err("a Git failure that speaks propagates");
    assert!(
        matches!(&spoken, UpstrokeError::Git { message } if message.contains("rev-parse")),
        "the error names the command: {spoken}"
    );

    fs::write(
        fixture
            .manager
            .execution_root()
            .join("hooks-none")
            .join("post-checkout"),
        b"#!/bin/sh\nexit 0\n",
    )
    .expect("plant a hook");
    let refused = fixture
        .manager
        .quiet_object_lookup(&lookup(format!("{}^{{commit}}^", fixture.head)))
        .expect_err("the lookup propagates the runner's refusal rather than answering None");
    let message = refusal_of(&refused);
    assert!(
        message.contains("hook-free") && message.contains("post-checkout"),
        "the refusal must name its reason: {message}"
    );
    for (name, result) in [
        (
            "commit_parent",
            fixture.manager.commit_parent(&fixture.head),
        ),
        (
            "commit_tree_sha",
            fixture.manager.commit_tree_sha(&fixture.head),
        ),
    ] {
        let error = result.expect_err(&format!("{name} must refuse, not answer None"));
        let message = refusal_of(&error);
        assert!(
            message.contains("hook-free") && message.contains("post-checkout"),
            "{name}: the refusal must name its reason: {message}"
        );
    }
}

/// A prefix that resolves to a regular file cannot carry components below
/// it, and the filesystem said so; rejoining them lexically would hand back
/// exactly the unverified path `canonical_prefix` exists not to. Reported as
/// `NotADirectory` at the file, on every platform.
#[test]
fn canonical_prefix_refuses_a_prefix_that_is_a_regular_file_with_components_below_it() {
    let tree =
        acquire(&std::env::temp_dir(), "canonical-file-prefix").expect("acquire a scratch tree");
    let real = strip_verbatim(tree.path().canonicalize().expect("canonical scratch"));
    let file = real.join("file");
    fs::write(&file, "not a directory\n").expect("plant the file");
    let error = canonical_prefix(&file.join("child"))
        .expect_err("a regular file cannot carry components below it");
    assert!(
        matches!(
            &error,
            UpstrokeError::Io { path, source }
                if path == &file && source.kind() == std::io::ErrorKind::NotADirectory
        ),
        "the error names the file and says it is not a directory: {error}"
    );
}

/// Restores a directory's mode on drop, so a fixture made unreadable or
/// unwritable for one assertion is reclaimable again whatever the assertion
/// did.
#[cfg(unix)]
struct RestoreMode {
    path: PathBuf,
}

#[cfg(unix)]
impl Drop for RestoreMode {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt as _;
        match fs::set_permissions(&self.path, fs::Permissions::from_mode(0o755)) {
            Ok(()) => {}
            // Already gone: nothing to restore, and a second panic while
            // unwinding would abort the whole test process.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => panic!("restore the mode of {}: {error}", self.path.display()),
        }
    }
}

/// `add_worktree` read its intent with `is_file()`, which folds every
/// metadata failure into `false`: an `intents/` the process cannot search
/// answered `AddWithoutIntent`, "its durable intent does not exist", for an
/// intent that was there. A read failure is an error naming the intent.
/// Evaluated on the Unix legs, where a mode bit binds a non-root user.
#[cfg(unix)]
#[test]
fn an_intent_that_cannot_be_read_is_an_error_and_not_an_absent_intent() {
    use std::os::unix::fs::PermissionsExt as _;
    let fixture = Fixture::created("intent-unreadable");
    let slot = fixture.task("alpha", 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &slot)
        .expect("write the intent");
    let intents = fixture.manager.execution_root().join("intents");
    let _restore = RestoreMode {
        path: intents.clone(),
    };
    fs::set_permissions(&intents, fs::Permissions::from_mode(0o000)).expect("make it unsearchable");
    // The injection must bite: root, or a process holding CAP_DAC_OVERRIDE,
    // reads through a mode of 000, and this test would then measure nothing.
    let intent = fixture.manager.intent_path(&slot);
    assert!(
        fs::symlink_metadata(&intent).is_err(),
        "prerequisite not met: the mode bit did not bind (running as root or with \
         CAP_DAC_OVERRIDE); this test needs an unprivileged user"
    );

    let error = fixture
        .manager
        .add_worktree(&mut NoHooks, &slot, &fixture.head)
        .expect_err("an intent that cannot be read is not an intent that is absent");
    assert!(
        matches!(&error, UpstrokeError::Io { path, .. } if path == &intent),
        "the error names the intent it could not read: {error}"
    );
}

/// `remove_execution_root` discarded the result of removing an empty
/// scaffolding directory with `let _ =`, so a scaffolding directory nothing
/// could remove kept the root and the caller learnt only `Ok(false)`. The
/// failure now names the directory. Evaluated on the Unix legs, where a
/// mode bit binds a non-root user.
#[cfg(unix)]
#[test]
fn a_scaffolding_directory_that_cannot_be_removed_is_reported_not_swallowed() {
    use std::os::unix::fs::PermissionsExt as _;
    let fixture = Fixture::created("scaffolding-unremovable");
    let root = fixture.manager.execution_root().to_path_buf();
    let _restore = RestoreMode { path: root.clone() };
    fs::set_permissions(&root, fs::Permissions::from_mode(0o555))
        .expect("make the root unwritable");
    // The injection must bite: root, or a process holding CAP_DAC_OVERRIDE,
    // writes through a mode of 555, the removal would then succeed and the
    // fixture's root would be gone before the assertion.
    let probe = root.join("probe-write");
    if fs::create_dir(&probe).is_ok() {
        fs::remove_dir(&probe).expect("remove the probe");
        panic!(
            "prerequisite not met: the mode bit did not bind (running as root or with \
             CAP_DAC_OVERRIDE); this test needs an unprivileged user"
        );
    }

    let error = fixture
        .manager
        .remove_execution_root(&mut NoHooks, RootRemoval::AtFinalization)
        .expect_err("a scaffolding directory that cannot be removed is reported");
    assert!(
        matches!(
            &error,
            UpstrokeError::Filesystem { operation: "remove", path, .. }
                if path.starts_with(&root) && path != &root
        ),
        "the error names the removal and the scaffolding directory it could not remove: {error}"
    );
}

/// A **deletion** revalidates the chain, and refuses before it acts
/// (`PR5-WORKSPACE-009`).
///
/// `execution_root`: "every create/reclaim/**delete** revalidates."
/// `remove_execution_root` had three test callers and all three ran against
/// an intact chain, so deleting its `self.revalidate()?;` line changed
/// nothing observable — the create and reclaim thirds of the sentence were
/// covered and the delete third was not. That third is the one where the
/// consequence is a deletion outside the managed tree, so the sentinel here
/// is *outside* the fixture and its bytes are compared after.
#[test]
fn a_deletion_revalidates_the_chain_and_refuses_before_it_deletes() {
    let fixture = Fixture::created("delete-revalidates");
    let sentinel_dir = fixture.root.join("outside");
    fs::create_dir_all(&sentinel_dir).expect("sentinel directory");
    let sentinel = sentinel_dir.join("keepme.txt");
    let sentinel_bytes = b"a file the managed tree has no business deleting";
    fs::write(&sentinel, sentinel_bytes).expect("sentinel");

    // A validated component of the chain becomes a link to the sentinel's
    // directory, after derive already succeeded.
    let base = fixture.manager.base().to_path_buf();
    let moved = fixture.root.join("moved-away");
    fs::rename(&base, &moved).expect("move the real repository aside");
    plant_directory_link(&moved, &base);

    let message = refusal_of(
        &fixture
            .manager
            .remove_execution_root(&mut NoHooks, RootRemoval::AtFinalization)
            .expect_err("a deletion on a chain that changed refuses"),
    );
    assert!(
        message.contains("not a real directory"),
        "the refusal must name its reason: {message}"
    );
    assert!(
        fixture.manager.execution_root().exists(),
        "and it refused BEFORE acting: the execution root is still there"
    );
    assert_eq!(
        fs::read(&sentinel).expect("sentinel"),
        sentinel_bytes,
        "the sentinel outside the managed tree is byte-identical"
    );
}

/// A **reclaim** revalidates the chain, and refuses before it removes
/// anything.
///
/// `execution_root`: "every create/**reclaim**/delete revalidates." The
/// create third dies at
/// `a_symlink_below_the_private_root_refuses_the_execution_root` and the
/// delete third at the test above. The reclaim third had no fixture that
/// could see it: deleting `reclaim_intents`' own `self.revalidate()?;`
/// left the whole suite green on Linux and on the Windows guest.
///
/// **The shape is what makes it visible, and it is not the obvious one.**
/// `remove_worktree` and `remove_intent` each revalidate on their own
/// before they act, so the outer check is masked the moment there is
/// anything to remove — and every other fixture reaching `reclaim_intents`
/// does so with at least one intent written. The one shape where the outer
/// check is the sole guard is a reclaim over an execution root with **no
/// intents**, where an unguarded version answers `Ok([])` instead of the
/// containment refusal. The otherwise identical fixture that writes one
/// intent first was measured against that same edit and does **not**
/// distinguish it, so the emptiness below is the premise and is asserted
/// rather than assumed.
///
/// The sentinel is *outside* the fixture and its bytes are compared after,
/// for the reason the deletion test gives: what a reclaim through an
/// exchanged ancestor reaches is a removal outside the managed tree.
#[test]
fn a_reclaim_revalidates_the_chain_and_refuses_before_it_removes() {
    let fixture = Fixture::created("reclaim-revalidates");
    let sentinel_dir = fixture.root.join("outside");
    fs::create_dir_all(&sentinel_dir).expect("sentinel directory");
    let sentinel = sentinel_dir.join("keepme.txt");
    let sentinel_bytes = b"a file the managed tree has no business deleting";
    fs::write(&sentinel, sentinel_bytes).expect("sentinel");

    // The premise: nothing to remove, so no inner revalidation can stand in
    // for the outer one. A fixture that grew an intent here would still
    // pass and would stop measuring anything.
    assert!(
        fixture
            .manager
            .intents()
            .expect("the intents of a freshly created root")
            .is_empty(),
        "this fixture is the no-intent reclaim, and only that shape is \
             guarded by `reclaim_intents`' own revalidation"
    );

    // A validated component of the chain becomes a link to the sentinel's
    // directory, after derive already succeeded.
    let base = fixture.manager.base().to_path_buf();
    let moved = fixture.root.join("moved-away");
    fs::rename(&base, &moved).expect("move the real repository aside");
    plant_directory_link(&moved, &base);

    let message = refusal_of(
        &fixture
            .manager
            .reclaim_intents(&mut NoHooks)
            .expect_err("a reclaim on a chain that changed refuses"),
    );
    assert!(
        message.contains("not a real directory"),
        "the refusal must name its reason: {message}"
    );
    assert_eq!(
        fs::read(&sentinel).expect("sentinel"),
        sentinel_bytes,
        "the sentinel outside the managed tree is byte-identical"
    );
}

#[test]
fn nothing_outside_the_execution_root_is_ever_deleted() {
    let fixture = Fixture::created("containment");
    let outside = fixture.root.join("precious");
    fs::create_dir_all(&outside).expect("outside directory");
    fs::write(outside.join("keep.txt"), "keep\n").expect("outside file");

    let error = fixture
        .manager
        .contained(&outside)
        .expect_err("a path outside the root refuses");
    let message = refusal_of(&error);
    assert!(
        message.contains("outside the execution root"),
        "the refusal must name its reason: {message}"
    );
    assert!(outside.join("keep.txt").exists(), "and delete nothing");

    // The root itself is not inside itself: a removal that accepted it
    // would delete the whole root through a per-slot primitive.
    assert!(
        fixture
            .manager
            .contained(fixture.manager.execution_root())
            .is_err(),
        "the root is not a contained target of a slot removal"
    );
    fixture
        .manager
        .contained(&fixture.manager.execution_root().join("tasks").join("kx-g1"))
        .expect("a slot path is contained");
}

// `a_slot_name_that_could_escape_the_root_refuses` stood here and is gone: its
// six hostile names are a strict subset of
// `discovery_and_substitution::HOSTILE_SLOT_NAMES` and it
// drove one primitive of the eleven, which is the `bounded_grid` shape the
// grid test was written to replace. What it carried that the grid did not is
// the *legal* name — and that half is not redundant at all, so it has moved
// into the grid and now runs for every primitive rather than for
// `write_intent` alone.

/// Every public primitive **this scan can see** that turns a `&Slot` into a
/// path refuses a hostile name.
///
/// `a_slot_name_that_could_escape_the_root_refuses` exercised exactly one
/// primitive, `write_intent`. That is the `bounded_grid` failure this
/// project has recorded three times: the grid varies the hostile name and
/// holds the primitive fixed, so it stays green while
/// `candidate_stage`, `candidate_write_tree`, `proposal_cherry_pick`,
/// `repair_materialize` and `changed_paths` run `git add -A`,
/// `git write-tree`, `git cherry-pick` and `git diff` with a working
/// directory the name placed outside the execution root. `Slot`'s fields
/// are `pub`, so the name is caller data at every one of those entry
/// points.
///
/// **What the scan is, and what it cannot see** (PR #136 pass 3, finding 2;
/// noticed by this sweep at its start and not acted on, which is the honest
/// provenance). The set comes from matching two exact spellings in this
/// module's source — `slot: &Slot` and `-> Result<` — so it is a tripwire and
/// not a derivation. A primitive spelt `target: &Slot`, or one returning
/// `std::result::Result<…>`, is **invisible to it**: the derived set, this
/// grid and the scan's own positive control all stay green while that
/// primitive turns caller data into a path with nothing refusing for it. The
/// `seen_fns > 30` check in `slot_taking_fallible_primitives` confirms the scan
/// read some signatures. It cannot prove the full coverage §12 requires.
///
/// *This test names any primitive the scan finds that is missing from
/// `discovery_and_substitution::slot_primitive_calls`.* Other spellings can
/// pass undetected. The finding records both examples. Two text censuses
/// have already missed three cases between them, so this test does not
/// add a third census.
#[test]
fn every_slot_taking_primitive_refuses_a_hostile_slot_name() {
    let fixture = Fixture::created("slot-grid");
    let primitives = discovery_and_substitution::slot_primitive_calls(&fixture);

    let covered: BTreeSet<String> = primitives
        .iter()
        .map(|(name, _)| (*name).to_owned())
        .collect();
    assert_eq!(
        covered.len(),
        primitives.len(),
        "each primitive appears once"
    );
    assert_eq!(
        covered,
        slot_taking_fallible_primitives(),
        "the grid must match this module's slot-taking fallible `pub fn`s found by the \
         signature scan. Add missing entries to `discovery_and_substitution::slot_primitive_calls`"
    );

    let mechanisms: BTreeSet<&str> = HOSTILE_SLOT_NAMES.iter().map(|(_, why)| *why).collect();
    assert_eq!(
        mechanisms.len(),
        HOSTILE_SLOT_NAMES.len(),
        "every hostile name is a distinct escape mechanism, not a restatement"
    );
    assert_eq!(mechanisms.len(), 8, "eight distinct mechanisms");

    // Something outside the root that a successful escape would reach, so
    // "it refused" is not the only thing asserted.
    let outside = fixture.root.join("precious");
    fs::create_dir_all(&outside).expect("outside directory");
    fs::write(outside.join("keep.txt"), "keep\n").expect("outside file");

    // The legal name, driven through every primitive **before** the hostile
    // ones, because a primitive that refuses every slot name satisfies every
    // assertion below and this is the only thing that says otherwise. The
    // grid as it stood asserted refusals and nothing else, and the one test
    // that carried a legal-name control drove `write_intent` alone. Measured:
    // with `candidate_diff` returning a slot-name refusal for every call,
    // **this module's whole suite passed** — the primitive has no other
    // success-path driver here, and what caught it was a driver test two
    // modules away, which is not where a claim about this API belongs (§12,
    // the lowest layer that can observe the failure).
    //
    // A primitive may still fail here for its own reasons — `add_worktree`
    // has no durable intent, `proposal_cherry_pick` has no worktree — so what
    // is asserted is the *reason*: whatever else goes wrong, a legal name is
    // never refused as a slot name.
    let legal = Slot::Task {
        key: "ok_key-1".to_owned(),
        generation: 1,
    };
    for (name, call) in &primitives {
        if let Err(error) = call(&legal) {
            let message = refusal_of(&error);
            assert!(
                !message.contains("slot name"),
                "`{name}` refused the legal slot name `ok_key-1` as a slot name, so its \
                 refusals below say nothing about hostility: {message}"
            );
        }
    }

    for (name, call) in &primitives {
        for (hostile, why) in HOSTILE_SLOT_NAMES {
            let slot = Slot::Task {
                key: (*hostile).to_owned(),
                generation: 1,
            };
            let Err(error) = call(&slot) else {
                panic!("`{name}` accepted the slot name `{hostile}` ({why})")
            };
            let message = refusal_of(&error);
            assert!(
                message.contains("slot name"),
                "`{name}` must refuse `{hostile}` by naming the slot name: {message}"
            );
        }
    }

    assert_eq!(
        fs::read_to_string(outside.join("keep.txt")).expect("still there"),
        "keep\n",
        "and nothing outside the execution root was touched"
    );
}

// -----------------------------------------------------------------------
// INV-17: the ref primitives
// -----------------------------------------------------------------------

/// CAS-1's observer: every wait of a registry access the call makes is
/// counted, and either mends the registration the witness tore, so that the
/// attempt after it passes, or ends the access with `ends` as its error, as the
/// topology coordinator's wait does once a message it answered has ended its
/// command. Every funnel phase the call reaches is recorded.
struct WaitsOutATear {
    admin: PathBuf,
    ends: Option<&'static str>,
    pauses: usize,
    phases: Vec<(EffectSiteId, HookPhase)>,
}

impl WaitsOutATear {
    fn mending(admin: PathBuf) -> Self {
        Self {
            admin,
            ends: None,
            pauses: 0,
            phases: Vec::new(),
        }
    }
}

impl EffectHooks for WaitsOutATear {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        self.phases.push((site, phase));
        Injection::Proceed
    }

    fn refusal_cause(&self) -> Option<String> {
        None
    }

    fn registry_pause(&mut self, _pause: std::time::Duration) -> Result<(), UpstrokeError> {
        self.pauses += 1;
        if let Some(message) = self.ends {
            return Err(UpstrokeError::Refused {
                message: message.to_owned(),
            });
        }
        fs::write(self.admin.join("commondir"), "../..\n").expect("mend the torn commondir");
        match fs::remove_file(self.admin.join("locked")) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => panic!("unlock the torn registration: {error}"),
        }
    }
}

#[test]
fn an_unexpected_ref_under_the_run_namespace_refuses() {
    let fixture = Fixture::created("unexpected-refs");
    let namespace = "refs/upstroke/runs/run-1/";
    let mine = "refs/upstroke/runs/run-1/candidates/kalpha/1".to_owned();
    fixture
        .manager
        .create_ref_zero_old(
            &mut NoHooks,
            RefSite::CreateCandidates,
            &mine,
            &fixture.head,
        )
        .expect("create");
    fixture
        .manager
        .refuse_unexpected_refs(namespace, std::slice::from_ref(&mine))
        .expect("the namespace carries only what is expected");

    git(
        &fixture.base,
        &[
            "update-ref",
            "refs/upstroke/runs/run-1/stowaway",
            &fixture.seed,
        ],
    );
    let message = refusal_of(
        &fixture
            .manager
            .refuse_unexpected_refs(namespace, std::slice::from_ref(&mine))
            .expect_err("an unexpected ref refuses"),
    );
    assert!(
        message.contains("unexpected ref") && message.contains("stowaway"),
        "the refusal must name its reason and the ref: {message}"
    );
}

/// A **packed** unexpected ref refuses, and so does a **nested** one
/// (`PR5-WORKSPACE-033`).
///
/// `expected_failures_refusals[2]` is "unexpected refs under the run
/// namespace" with no exception for how Git happens to be storing them.
/// The test above plants its stowaway with a plain `update-ref` and never
/// runs `pack-refs`, so the stowaway is a loose file and rewriting
/// `refs_under` to walk `<common git dir>/refs` and ignore `packed-refs`
/// entirely still found it. Nothing in this file called `pack-refs` at all,
/// and no fixture nested a ref deeper than the two-level
/// `candidates/kalpha/1`.
#[test]
fn a_packed_or_nested_unexpected_ref_refuses_too() {
    let fixture = Fixture::created("packed-refs");
    let namespace = "refs/upstroke/runs/run-1/";
    let mine = "refs/upstroke/runs/run-1/candidates/kalpha/1".to_owned();
    fixture
        .manager
        .create_ref_zero_old(
            &mut NoHooks,
            RefSite::CreateCandidates,
            &mine,
            &fixture.head,
        )
        .expect("create");

    let nested = "refs/upstroke/runs/run-1/candidates/kalpha/deeper/still/1";
    git(&fixture.base, &["update-ref", nested, &fixture.seed]);
    git(&fixture.base, &["pack-refs", "--all"]);
    assert!(
        fixture.base.join(".git/packed-refs").is_file(),
        "the fixture really packed the refs"
    );
    assert!(
        !fixture.base.join(".git").join(nested).exists(),
        "and the stowaway is no longer a loose file, which is the whole point"
    );

    let listed: Vec<String> = fixture
        .manager
        .refs_under(namespace)
        .expect("enumerate")
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert!(
        listed.contains(&nested.to_owned()),
        "a packed ref is still a ref under the namespace: {listed:?}"
    );

    let message = refusal_of(
        &fixture
            .manager
            .refuse_unexpected_refs(namespace, std::slice::from_ref(&mine))
            .expect_err("a packed, nested, unexpected ref refuses"),
    );
    assert!(
        message.contains("unexpected ref") && message.contains("deeper/still"),
        "the refusal must name the packed nested ref: {message}"
    );

    // And every ref is still exactly where it was: a refusal acts on
    // nothing.
    assert_eq!(
        fixture.manager.direct_ref_target(&mine).expect("read"),
        Some(fixture.head.clone())
    );
    assert_eq!(
        fixture.manager.direct_ref_target(nested).expect("read"),
        Some(fixture.seed.clone())
    );
}

// -----------------------------------------------------------------------
// Intents: synced before the add, and reclaimed
// -----------------------------------------------------------------------

/// A refusal at `Before(Worktree.Add)` refuses **before any effect**
/// (`PR5-CONF-003`).
///
/// `identity` says "the funnel itself calls hook(Before, site) -> primitive
/// -> hook(After, site)" and `scope` requires "every effect through typed
/// funnel APIs taking a site". `add_worktree`'s scaffolding
/// `fs::create_dir_all` sat *outside* the `funnel(...)` call, so the Before
/// hook was not the first thing that happened: the directory was already on
/// disk when the refusal was returned. The module doc at the top of this file
/// claims "every effect is issued inside a `funnel` call", and
/// `effects/wrappers.toml` classified `add_worktree` as `effect_free` —
/// which that file defines as "reaches no effect of its own".
///
/// The two axes this crosses are the *hook answer* and the *filesystem*. The
/// sibling `refs_and_intents::the_intent_and_its_directory_are_synced_before_the_add_begins`
/// holds the hook answer at `Proceed` and reads the durability
/// ledger; every other add test proceeds too. What varies here is the
/// answer — `Injection::Error` at the add's Before — and what is held
/// constant is the state the effect would change: the scaffolding directory
/// is asserted absent before the call, so its absence afterwards is the
/// claim rather than an accident of the fixture.
#[test]
fn a_refusal_at_the_adds_before_hook_leaves_the_filesystem_untouched() {
    /// Refuses at the add's `Before`, and records that it did.
    #[derive(Default)]
    struct RefuseAtAddBefore {
        refused: bool,
    }

    impl EffectHooks for RefuseAtAddBefore {
        fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
            if site == EffectSiteId::Worktree(WorktreeSite::Add) && phase == HookPhase::Before {
                self.refused = true;
                return Injection::Error;
            }
            Injection::Proceed
        }

        fn refusal_cause(&self) -> Option<String> {
            None
        }
    }

    let fixture = Fixture::created("add-before-refusal");
    let slot = fixture.task("alpha", 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &slot)
        .expect("the intent must be durable, or the add refuses for another reason");

    // The directory the effect would create. `slot_path` is private to the
    // manager, so it is derived the way the funnel derives it and then
    // asserted absent — a fixture that already had it would pass this test
    // for a funnel that created it far too early.
    let target = fixture.manager.execution_root().join(slot.relative());
    let scaffolding = target
        .parent()
        .expect("the slot target has a parent")
        .to_path_buf();
    let _ = fs::remove_dir_all(&scaffolding);
    assert!(
        !scaffolding.exists(),
        "the premise: the scaffolding directory must be absent before the call"
    );

    let mut hooks = RefuseAtAddBefore::default();
    let refusal = fixture
        .manager
        .add_worktree(&mut hooks, &slot, &fixture.head)
        .expect_err("the armed Before hook must refuse the add");
    assert!(
        hooks.refused,
        "the hook never fired, so nothing here is measured"
    );
    assert!(
        refusal.to_string().contains("before"),
        "the refusal must name the phase it came from: {refusal}"
    );
    assert!(
        !scaffolding.exists(),
        "the add's Before hook refused and {} exists anyway: an effect ran \
             before the funnel's first hook",
        scaffolding.display()
    );
    assert!(
        !target.exists(),
        "the worktree itself must not exist either: {}",
        target.display()
    );
}

/// A non-canonical intent name beside the canonical one is refused before
/// anything is removed (`PR118-RECLAIM-REGRESSION-PINNED-AT-PARSER-ONLY`).
///
/// `str::parse` reads `03` as 3, so before `Slot::from_intent_name` compared
/// the parsed slot with its own rendering, `tasks.kalpha-g03.intent` produced
/// the slot whose intent file is `tasks.kalpha-g3.intent`: reclaim removed the
/// legitimate worktree and the canonical intent and left the `g03` file for
/// every later start to enumerate again. The parser's own test pins the
/// verdict; this one pins the composition through `intents()` and
/// `reclaim_intents()`: the walk refuses the file it cannot account for, the
/// refusal names the file, and it comes before any removal.
#[test]
fn reclaim_refuses_a_non_canonical_intent_name_before_removing_anything() {
    let fixture = Fixture::created("non-canonical-intent");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 3);
    let worktree = fixture.manager.slot_path(&slot);
    let canonical = fixture.manager.intent_path(&slot);
    assert!(
        worktree.is_dir() && canonical.is_file(),
        "the legitimate slot exists before the stray file is planted"
    );
    let bytes = fs::read(&canonical).expect("read the canonical intent");
    let stray = canonical.with_file_name("tasks.kalpha-g03.intent");
    fs::write(&stray, &bytes).expect("plant the non-canonical intent");

    let error = fixture
        .manager
        .reclaim_intents(&mut NoHooks)
        .expect_err("the walk refuses a file no slot renders");
    assert!(
        matches!(
            &error,
            UpstrokeError::Git { message }
                if message.contains("unexpected file `tasks.kalpha-g03.intent`")
        ),
        "refused for the wrong reason: {error}"
    );
    assert!(worktree.is_dir(), "the legitimate worktree is untouched");
    assert_eq!(
        fs::read(&canonical).expect("read the canonical intent back"),
        bytes,
        "the canonical intent is untouched"
    );
    assert!(
        stray.is_file(),
        "the stray file is left for the operator: nothing is deleted on inference"
    );
}

#[test]
fn reclaim_removes_the_registration_whose_commondir_is_empty() {
    let fixture = Fixture::created("empty-commondir");
    let slot = fixture.task("alpha", 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &slot)
        .expect("intent");
    let path = fixture.manager.slot_path(&slot);
    register_unpopulated(&fixture, &path);
    let admin = fixture
        .manager
        .revalidate_removal(&path)
        .expect("admin dir")
        .expect("registered");
    fs::write(admin.join("commondir"), []).expect("truncate commondir");

    fixture
        .manager
        .reclaim_intents(&mut NoHooks)
        .expect("the exact registration is recoverable without Git enumeration");
    assert!(!path.exists(), "the unpopulated checkout stays absent");
    assert!(!admin.exists(), "the proved registration is removed");
    assert!(!fixture.manager.intent_path(&slot).exists());
    fixture
        .manager
        .worktree_records()
        .expect("Git enumeration works again");
}

/// `PR5-RD-002`'s fixture V8: two intents, and the registration of the one
/// that sorts **second** is the one a killed `git worktree add` leaves —
/// `locked` holding `initializing` and a zero-length `commondir`.
struct TornBehindAnother {
    alpha: Slot,
    bravo: Slot,
    alpha_path: PathBuf,
    bravo_path: PathBuf,
    alpha_admin: PathBuf,
    bravo_admin: PathBuf,
}

impl TornBehindAnother {
    /// Build it in `fixture`, asserting the premise rather than assuming it:
    /// the torn slot sorts behind an intent a reclaim reaches first — with the
    /// torn slot first, reclaiming slot by slot converged as well — and Git's
    /// enumeration dies on it.
    fn build(fixture: &Fixture) -> Self {
        let alpha = fixture.add_task(&mut NoHooks, "alpha", 1);
        let bravo = fixture.add_task(&mut NoHooks, "bravo", 1);
        let alpha_path = fixture.manager.slot_path(&alpha);
        let bravo_path = fixture.manager.slot_path(&bravo);
        let admin_of = |path: &Path| {
            fixture
                .manager
                .revalidate_removal(path)
                .expect("admin dir")
                .expect("registered")
        };
        let alpha_admin = admin_of(&alpha_path);
        let bravo_admin = admin_of(&bravo_path);
        fs::write(bravo_admin.join("locked"), "initializing\n")
            .expect("the lock the add holds until it finishes");
        fs::write(bravo_admin.join("commondir"), [])
            .expect("the file the add opened and never wrote");
        assert_eq!(
            fixture.manager.intents().expect("intents"),
            vec![alpha.clone(), bravo.clone()],
            "the torn slot sorts second, behind an intent the reclaim reaches first"
        );
        assert_enumeration_dies_on(fixture, &bravo_admin);
        Self {
            alpha,
            bravo,
            alpha_path,
            bravo_path,
            alpha_admin,
            bravo_admin,
        }
    }

    /// Both slots reclaimed: no intent, no checkout, no registration, and Git
    /// enumerates again without either.
    fn assert_reclaimed(&self, fixture: &Fixture) {
        assert!(
            fixture.manager.intents().expect("intents").is_empty(),
            "both intents are reclaimed"
        );
        assert!(
            !self.alpha_path.exists() && !self.bravo_path.exists(),
            "both checkouts are gone"
        );
        assert!(
            !self.bravo_admin.exists(),
            "the torn registration is removed as the proved registration it is"
        );
        assert!(!self.alpha_admin.exists(), "and the healthy one is pruned");
        let records = fixture
            .manager
            .worktree_records()
            .expect("Git enumerates again");
        assert!(
            records.iter().all(|record| {
                !record.path().ends_with("kalpha-g1") && !record.path().ends_with("kbravo-g1")
            }),
            "neither slot is registered: {records:?}"
        );
    }
}

/// **A repair the removal's gate refuses to plan removes nothing and keeps
/// the refusal.** The repair binds every other intent's registration under
/// `WriterProof::Unknown`, whatever the caller holds, because an intent's
/// removal is not told what the caller can prove about writers; that gate
/// refuses a registration whose `gitdir` is empty beside a `locked`, the
/// state an add killed inside its first two writes leaves (on disk, an add in
/// flight). Here the user's own worktree outside the root is in that state,
/// beside fixture V8. `alpha`'s forced removal passes it over under
/// `WriterProof::NoWriterAlive`, as finalization's does; `alpha`'s intent
/// removal then finds Git's enumeration dying on `bravo`, cannot plan the
/// repair, removes nothing, and returns the enumeration's own refusal — the
/// best-effort repair's failure path, observed.
#[test]
fn a_repair_the_removal_gate_cannot_plan_removes_nothing_and_keeps_the_refusal() {
    let fixture = Fixture::created("torn-unplannable");
    let foreign = fixture.root.join("user-worktree");
    git_os(
        &fixture.base,
        &[
            OsStr::new("worktree"),
            OsStr::new("add"),
            OsStr::new("-q"),
            OsStr::new("--detach"),
            foreign.as_os_str(),
            OsStr::new(&fixture.head),
        ],
    );
    let unbindable = fixture
        .manager
        .revalidate_removal(&foreign)
        .expect("admin dir")
        .expect("registered");
    let torn = TornBehindAnother::build(&fixture);
    fs::write(unbindable.join("locked"), "initializing\n")
        .expect("the lock the add holds until it finishes");
    fs::write(unbindable.join("gitdir"), []).expect("the gitdir the add opened and never wrote");
    let bravo_before = tree_bytes(&torn.bravo_admin);

    let passed_over = fixture
        .manager
        .remove_worktree_proving(&mut NoHooks, &torn.alpha, WriterProof::NoWriterAlive)
        .expect("alpha's worktree, the unbindable registration passed over");
    assert_eq!(passed_over, vec![unbindable.clone()]);
    let message = refusal_of(
        &fixture
            .manager
            .remove_intent(&mut NoHooks, &torn.alpha)
            .expect_err("a repair that cannot be planned keeps the enumeration's refusal"),
    );
    assert!(
        message.contains("kbravo-g1") && message.contains("commondir"),
        "the refusal is Git's enumeration dying on bravo's registration: {message}"
    );
    assert_eq!(
        tree_bytes(&torn.bravo_admin),
        bravo_before,
        "bravo's torn registration is untouched"
    );
    assert!(
        unbindable.join("locked").exists(),
        "and so is the unbindable one"
    );
    assert!(
        fixture.manager.intent_path(&torn.alpha).exists(),
        "and alpha's intent stays"
    );
}

/// Two intended slots: `bravo`, whose registration is torn the way a killed
/// `git worktree add` leaves it, and `charlie`, whose registration has lost
/// its `gitdir` — no `locked`, its checkout and its intent kept — so that no
/// registration binds `charlie`'s checkout and a repair's plan passes it over.
/// Git's enumeration skips that entry and `git worktree prune` deletes it.
/// `charlie`'s forced removal converges from it while `<common git
/// dir>/worktrees` exists
/// (`an_absent_registration_gitdir_is_already_gone_for_forced_cleanup`), and,
/// since closure 3 of the external-prune follow-up, once that directory is
/// absent too, its checkout's `.git` naming an entry of the absent store
/// (`a_missing_stored_worktree_directory_converges_removing_only_the_checkout`;
/// until then it refused there).
struct TornBesideUnbound {
    bravo: Slot,
    charlie: Slot,
    bravo_path: PathBuf,
    charlie_path: PathBuf,
    bravo_admin: PathBuf,
}

impl TornBesideUnbound {
    fn build(fixture: &Fixture) -> Self {
        let bravo = fixture.add_task(&mut NoHooks, "bravo", 1);
        let charlie = fixture.add_task(&mut NoHooks, "charlie", 1);
        let bravo_path = fixture.manager.slot_path(&bravo);
        let charlie_path = fixture.manager.slot_path(&charlie);
        let charlie_admin = fixture
            .manager
            .revalidate_removal(&charlie_path)
            .expect("admin dir")
            .expect("registered");
        fs::remove_file(charlie_admin.join("gitdir"))
            .expect("charlie's registration loses its gitdir");
        assert_eq!(
            fixture
                .manager
                .revalidate_removal(&charlie_path)
                .expect("the gate reads the store"),
            None,
            "no registration binds charlie's checkout"
        );
        let bravo_admin = tear_registration(&fixture.manager, &bravo_path);
        assert_enumeration_dies_on(fixture, &bravo_admin);
        Self {
            bravo,
            charlie,
            bravo_path,
            charlie_path,
            bravo_admin,
        }
    }

    /// `charlie`'s forced removal and its retry both converge, and its
    /// checkout is gone.
    fn assert_charlie_reclaimable(&self, fixture: &Fixture) {
        for attempt in ["charlie's forced removal", "and its retry"] {
            fixture
                .manager
                .remove_worktree(&mut NoHooks, &self.charlie)
                .unwrap_or_else(|error| panic!("{attempt} converges: {error}"));
        }
        assert!(
            !self.charlie_path.exists(),
            "charlie's checkout is reclaimed"
        );
    }
}

/// A relative registration, Git 2.48's `worktree.useRelativePaths` form, is
/// joined to its registration directory and canonicalised, so the slot's own
/// registration rewritten relative still binds the slot; one that resolves to a
/// foreign directory inside the root refuses by containment, as an absolute
/// one would.
#[test]
fn a_relative_registration_still_binds_its_checkout() {
    let fixture = Fixture::created("relative-registration");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let path = fixture.manager.slot_path(&slot);
    let admin = fixture
        .manager
        .revalidate_removal(&path)
        .expect("admin dir")
        .expect("registered");
    let relative = relative_from(&admin, &path.join(".git"));
    assert!(
        relative.starts_with(".."),
        "the fixture wrote a relative path"
    );
    fs::write(admin.join("gitdir"), format!("{}\n", relative.display())).expect("relative gitdir");
    let bound = fixture
        .manager
        .revalidate_removal(&path)
        .expect("a relative registration resolves")
        .expect("and still binds the slot");
    assert_eq!(bound, admin);

    let foreign = fixture.manager.execution_root().join("foreign");
    fs::create_dir_all(&foreign).expect("a foreign directory inside the root");
    let relative = relative_from(&admin, &foreign);
    fs::write(
        admin.join("gitdir"),
        format!("{}/.git\n", relative.display()),
    )
    .expect("relative gitdir naming the foreign directory");
    fixture
        .manager
        .revalidate_removal(&path)
        .expect_err("a registration resolving to a foreign directory inside the root refuses");

    // A relative registration whose checkout does not exist and which climbs
    // above the filesystem root refuses by name at the decoder, where before
    // the join was handed to canonicalisation with its `..` intact and the
    // absent checkout was read as "not this registration".
    let depth = fs::canonicalize(&admin)
        .expect("admin exists")
        .components()
        .filter(|component| matches!(component, std::path::Component::Normal(_)))
        .count();
    let mut climb = PathBuf::new();
    for _ in 0..=depth {
        climb.push("..");
    }
    climb.push("absent");
    climb.push(".git");
    fs::write(admin.join("gitdir"), format!("{}\n", climb.display())).expect("climbing gitdir");
    let refused = fixture
        .manager
        .revalidate_removal(&path)
        .expect_err("a relative registration that climbs above the root refuses by name");
    assert!(
        refused
            .to_string()
            .contains("climbs above the filesystem root"),
        "{refused}"
    );
}

/// The registration `git worktree add` leaves when it is killed after it has
/// written `gitdir` but before `commondir` or `HEAD` holds its bytes — the
/// files it writes one at a time, each opened and truncated before it is
/// written, so a kill inside either leaves it empty (measured by PR10's ST-07
/// sampler, `~/pr10-evidence/r3/sampler-prefix-instrumented.log`, runs 20 and
/// 22 of thirty). Git's own enumeration cannot report it: an empty
/// `commondir` makes `git worktree list` die before any record, and an empty
/// `HEAD` prints a record with neither a branch nor a detached mark, which the
/// parser refuses (`PR172-SAMPLER-REFUSED-A-TORN-WORKTREE-LIST-RECORD`). So a
/// classifier that asked Git answered an error where the frozen enums
/// register a class (`SWEEP-WORKTREE-012`). It reads the registration itself,
/// byte-safe, as the removal binds it, and answers the class the state is:
/// registered, locked by the add that never finished, unpopulated. Forced
/// removal converges on both, and Git enumerates again afterwards.
#[test]
fn a_registration_git_cannot_enumerate_classifies_as_unpopulated_and_converges() {
    for torn in ["commondir", "HEAD"] {
        let fixture = Fixture::created(&format!("torn-{}", torn.to_lowercase()));
        let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
        let path = fixture.manager.slot_path(&slot);
        let admin = fixture
            .manager
            .revalidate_removal(&path)
            .expect("admin dir")
            .expect("registered");
        fs::write(admin.join("locked"), "initializing\n")
            .expect("the lock the add holds until it finishes");
        fs::write(admin.join(torn), []).expect("the file the add opened and never wrote");
        fixture.manager.worktree_records().expect_err(&format!(
            "{torn}: Git's enumeration cannot report this registration"
        ));

        let site = EffectSiteId::Worktree(WorktreeSite::Add);
        let target = ResidueTarget::new(&fixture.base).at(&path);
        assert_eq!(
            classify(site, &target),
            ObjectResidue::Internal,
            "{torn}: registered, locked by the add that never finished, unpopulated"
        );
        assert_eq!(
            observed_residue_elements(site, &target).expect("observe"),
            vec![ResidueElement::RegisteredUnpopulatedWorktree],
            "{torn}"
        );

        fixture
            .manager
            .remove_worktree(&mut NoHooks, &slot)
            .expect("forced removal converges on a registration that names its checkout");
        assert!(
            !path.exists() && !admin.exists(),
            "{torn}: the checkout and the registration are gone"
        );
        assert!(
            fixture
                .manager
                .worktree_records()
                .expect("Git enumerates again")
                .iter()
                .all(|record| !record.path().ends_with("kalpha-g1")),
            "{torn}"
        );
    }
}

/// The registration reader the classifier gained in PR10's round 3
/// (`registration_for`) enters `common_git_dir`, which read Git's answer as
/// UTF-8: in a repository whose path holds a byte no UTF-8 spells, an absent
/// add target — no registration, no checkout, the shape every first `add`
/// starts from — errored where the merge base's reader, which decoded Git's
/// NUL-delimited enumeration byte for byte, answered `ObjectResidue::None`
/// (the round-4 regression lens, P2-2; the decoder defect for a populated
/// worktree is `PR128-REVIEW2-PATHS-READ-AS-UTF8`'s and stays filed). A raw
/// repository, not `Fixture::created`: the fixture's own manager derivation
/// reaches the same reader. Unix, where such a path exists at all — and not
/// on every Unix filesystem: APFS refuses the name with `EILSEQ` ("Illegal
/// byte sequence", errno 92 on macOS; CI's `test (macos-latest)` job at
/// `96bf1944`), so the directory is probed first and the test is skipped,
/// saying why and with the errno it saw, where the name cannot be made — on
/// such a filesystem the shape the test guards against cannot arise either.
/// Linux makes the name and measures the decoder.
#[cfg(unix)]
#[test]
fn an_absent_add_target_in_a_byte_named_repository_still_classifies() {
    use std::os::unix::ffi::OsStringExt as _;
    let tree = scratch("byte-named-repository");
    let root = tree.path();
    let repo = root.join(std::ffi::OsString::from_vec(b"repo-\xff".to_vec()));
    match fs::create_dir_all(&repo) {
        Ok(()) => {}
        Err(error) if error.raw_os_error() == Some(libc::EILSEQ) => {
            eprintln!(
                "skipped: this filesystem refuses a directory name that is not UTF-8 — {error} \
                 (errno {:?}, EILSEQ) — so the byte-named repository the decoder is measured on \
                 cannot exist here, and neither can the shape this test guards against",
                error.raw_os_error()
            );
            return;
        }
        Err(error) => panic!("a repository directory Git can name and UTF-8 cannot: {error}"),
    }
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["config", "user.email", "tests@upstroke.local"],
        &["config", "user.name", "upstroke tests"],
    ] {
        let output = git_out(&repo, args);
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    fs::write(repo.join("a.txt"), "one\n").expect("seed file");
    for args in [&["add", "-A"][..], &["commit", "-q", "-m", "seed"]] {
        let output = git_out(&repo, args);
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let target = root.join("not-added");
    assert!(
        !target.exists(),
        "the add target is absent: nothing was ever added there"
    );

    assert_eq!(
        classify_object_residue(
            EffectSiteId::Worktree(WorktreeSite::Add),
            &ResidueTarget::new(&repo).at(&target),
        )
        .expect("valid Unix repository path"),
        ObjectResidue::None,
        "an absent target in a byte-named repository is unregistered, as at the merge base"
    );
}

#[test]
fn malformed_gitdir_refuses_before_removal() {
    for (case, bytes) in [("empty", &b""[..]), ("partial", &b"not-a-dot-git-path"[..])] {
        let fixture = Fixture::created(&format!("bad-gitdir-{case}"));
        let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
        let path = fixture.manager.slot_path(&slot);
        let admin = fixture
            .manager
            .revalidate_removal(&path)
            .expect("admin dir")
            .expect("registered");
        fs::write(admin.join("gitdir"), bytes).expect("replace gitdir");

        fixture
            .manager
            .remove_worktree(&mut NoHooks, &slot)
            .expect_err("unbound registration refuses");
        assert!(path.exists(), "{case}: refusal precedes checkout deletion");
        assert!(
            admin.exists(),
            "{case}: refusal precedes registration deletion"
        );
    }
}

impl WorkspaceManager {
    /// The binding the plain funnel makes: `revalidate_removal_proving` under
    /// `WriterProof::Unknown`, its admin directory alone.
    fn revalidate_removal(&self, target: &Path) -> Result<Option<PathBuf>, UpstrokeError> {
        self.revalidate_removal_proving(target, WriterProof::Unknown)
            .map(|binding| binding.admin)
    }
}

#[cfg(unix)]
#[test]
fn tree_bytes_detects_a_file_replaced_by_a_link_to_equal_contents() {
    let scratch = acquire(&std::env::temp_dir(), "tree-bytes-file-link").expect("scratch tree");
    let root = scratch.path().join("observed");
    fs::create_dir(&root).expect("observed directory");
    let file = root.join("file");
    let target = scratch.path().join("same-bytes");
    fs::write(&file, b"unchanged bytes\n").expect("original file");
    fs::write(&target, b"unchanged bytes\n").expect("equal-content target");
    let before = tree_bytes(&root);

    fs::remove_file(&file).expect("remove original file");
    std::os::unix::fs::symlink(&target, &file).expect("substitute the link");
    assert_eq!(
        fs::read(&file).expect("read through the link"),
        b"unchanged bytes\n",
        "a snapshot that follows the link would see the original bytes"
    );
    assert_ne!(
        tree_bytes(&root),
        before,
        "file-to-link substitution must change the refusal snapshot"
    );
}

#[test]
fn tree_bytes_detects_a_directory_replaced_by_a_link_to_equal_contents() {
    let scratch =
        acquire(&std::env::temp_dir(), "tree-bytes-directory-link").expect("scratch tree");
    let root = scratch.path().join("observed");
    let directory = root.join("directory");
    let target = scratch.path().join("same-tree");
    fs::create_dir_all(&directory).expect("original directory");
    fs::create_dir(&target).expect("target directory");
    fs::write(directory.join("file"), b"unchanged bytes\n").expect("original contents");
    fs::write(target.join("file"), b"unchanged bytes\n").expect("equal-content target");
    let before = tree_bytes(&root);

    fs::remove_file(directory.join("file")).expect("remove original contents");
    fs::remove_dir(&directory).expect("remove original directory");
    plant_directory_link(&target, &directory);
    assert_eq!(
        fs::read(directory.join("file")).expect("read through the directory link"),
        b"unchanged bytes\n",
        "a snapshot that follows the link would see the original subtree"
    );
    assert_ne!(
        tree_bytes(&root),
        before,
        "directory-to-link substitution must change the refusal snapshot"
    );
}

/// What `git worktree add` leaves when it is killed before it writes `gitdir`,
/// and what `remove_worktree` does with it. Measured under strace on git
/// 2.43.0, the add writes in this order: the admin directory, `locked`
/// (`initializing`), the checkout directory, `gitdir`, the checkout's `.git`
/// pointer, `HEAD`, `commondir`, then the checkout through child processes; on
/// the run measured, `locked` was unlinked as the last syscall. A kill between
/// opening `gitdir` -- which creates it, zero-length -- and writing it leaves
/// exactly an admin directory holding `locked` and a zero-length `gitdir`, and
/// an empty checkout directory with no pointer.
///
/// Three facts, each asserted because each was believed otherwise once.
///
/// The classifier answers `None` for it, and that answer is a **hole**, not a
/// verdict: `None` is defined as "nothing was written", and here an intent,
/// an admin directory, `locked`, `gitdir` and a checkout directory were
/// written. The classifier reads registration through `git worktree list`,
/// which skips a registration it reads zero bytes from, so `record_for`
/// answers `None`, the element list is empty, and the state is invisible to
/// the site's residue contract even though it is durable. The sampler runs
/// the tabled recovery for every sample and requires every one to recover, so
/// a sample landing in this window is the sampler's `forced removal
/// converges` red.
///
/// `remove_worktree` **refuses** it, with a diagnostic naming this admin
/// directory and nothing else, and the residue blocks every removal through
/// this funnel in the repository, not only this slot's. That is pinned as what
/// the public `WorkspaceManager` library API does today. Since #329 the
/// removal's scan is a tolerant registry access, so on disk alone this state
/// is a write in flight and is attempted past until the access's deadline;
/// the refusal then arrives as `UpstrokeError::RegistryRefused`, resumable and
/// never Git state, carrying that diagnostic as its last failure
/// (`48f2af7a:reviews/2026-10-01-pr11-follow-up-b-record.md`, §3.6). The shipped CLI's
/// `upstroke resume` uses the separate `Workspace::reclaim_gate_workspaces`
/// path, which never decodes a registration's `gitdir`; this test does not
/// reproduce a refusal in that path. `DESIGN.md` §15's reclaim sentence is
/// about those gate/review worktrees. The engine's task-slot callers are in
/// its crate-private schema-4 topology, and `reclaim_intents` has no non-test
/// caller within this repository, but external library callers can use the
/// public manager directly.
/// The design is silent about a task registration this funnel cannot bind;
/// `RESIDUE-UNBINDABLE-TASK-REGISTRATION-HAS-NO-DESIGN-SENTENCE` records that
/// gap and the measurements a sentence needs. On disk this state is
/// indistinguishable from an add in flight in the same window -- `locked` is
/// present in both -- and a skip here was measured to delete the checkout
/// beneath a live writer's registration (PR #151 pass 1), so the refusal is
/// not to be relaxed on disk state alone. What relaxes it is a proof about
/// writers, `WriterProof::NoWriterAlive`, and the sibling
/// `a_torn_registration_is_passed_over_and_the_slot_converges_when_no_writer_is_alive`
/// holds that form to what it may and may not touch.
///
/// What each refusal is checked against is a snapshot -- relative path to
/// directory, bytes or link target -- of four trees, taken before and compared
/// whole after: the unrelated slot's populated checkout, this slot's empty
/// checkout directory, the whole `.git/worktrees/` store (the stale entry and
/// the unrelated slot's administrative directory alike), and the intents
/// directory. The same four trees at both refusals; the unrelated slot exists
/// before the first. Checking named files would let a removal that deleted
/// the rest pass, and checking the checkout without its administrative
/// directory would let a removal that deleted the unrelated slot's `index`
/// pass.
#[test]
fn an_add_killed_before_it_wrote_gitdir_is_unlisted_and_refuses_forced_cleanup() {
    let fixture = Fixture::created("add-killed-before-gitdir");
    let slot = fixture.task("alpha", 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &slot)
        .expect("intent");
    let path = fixture.manager.slot_path(&slot);
    let name = path
        .file_name()
        .expect("a slot path has a final component")
        .to_os_string();
    let worktrees = fixture.manager.common_git_dir.join("worktrees");
    let stale = worktrees.join(&name);
    fs::create_dir_all(&stale).expect("the admin directory the add makes first");
    fs::write(stale.join("locked"), "initializing\n").expect("the lock the add writes next");
    fs::write(stale.join("gitdir"), []).expect("the gitdir the add opened and never wrote");
    fs::create_dir_all(&path).expect("the checkout directory the add made, still empty");
    let intents = fixture
        .manager
        .intent_path(&slot)
        .parent()
        .expect("an intent lives in a directory")
        .to_path_buf();
    let expected = format!(
        "worktree registration {} has an empty gitdir",
        stale.display()
    );

    // An unrelated, populated slot, present for both refusals: its checkout
    // and its administrative directory are in every comparison below.
    let other = fixture.add_task(&mut NoHooks, "beta", 1);
    let other_path = fixture.manager.slot_path(&other);
    fs::write(other_path.join("witness.txt"), "unrelated slot\n").expect("plant a file");
    let snapshot = || {
        (
            tree_bytes(&other_path),
            tree_bytes(&path),
            tree_bytes(&worktrees),
            tree_bytes(&intents),
        )
    };

    // The classifier's hole: durable state it reads as nothing, because Git
    // does not list it.
    let site = EffectSiteId::Worktree(WorktreeSite::Add);
    let target = ResidueTarget::new(&fixture.base).at(&path);
    assert!(
        !fixture
            .manager
            .worktree_records()
            .expect("Git enumerates")
            .iter()
            .any(|record| canonical_prefix(record.path()).ok() == canonical_prefix(&path).ok()),
        "`git worktree list` skips a zero-length gitdir"
    );
    assert_eq!(classify(site, &target), ObjectResidue::None);
    assert_eq!(
        observed_residue_elements(site, &target).expect("observe"),
        Vec::<ResidueElement>::new(),
        "no registered element sees an admin directory Git does not enumerate"
    );

    // The refusal, for this slot: the diagnostic names this admin directory
    // and nothing else, and none of the four trees changed. It is the scan's
    // last failure, after the access's deadline.
    let refused = |error: &UpstrokeError| match error {
        UpstrokeError::RegistryRefused { message } => {
            message.ends_with(&format!("the last failed with: git error: {expected}"))
        }
        _ => false,
    };
    let before = snapshot();
    assert!(
        before.0.len() > 3 && before.2.len() > 4,
        "the unrelated checkout and the worktree store hold more than a named check would \
         cover: {:?} / {:?}",
        before.0.keys().collect::<Vec<_>>(),
        before.2.keys().collect::<Vec<_>>()
    );
    let error = fixture
        .manager
        .remove_worktree(&mut NoHooks, &slot)
        .expect_err("a registration that names nothing refuses");
    assert!(refused(&error), "expected `{expected}`, got: {error}");
    assert_eq!(
        snapshot(),
        before,
        "the refusal changed nothing in either checkout, the worktree store or the intents"
    );

    // ... and for every other slot through this funnel, which is what makes
    // the residue a finding rather than a stuck sample.
    let before = snapshot();
    let error = fixture
        .manager
        .remove_worktree(&mut NoHooks, &other)
        .expect_err("identification enumerates every registration");
    assert!(
        refused(&error),
        "the same diagnostic, naming the stale directory, for an unrelated slot: {error}"
    );
    assert_eq!(
        snapshot(),
        before,
        "the refusal changed nothing in either checkout, the worktree store or the intents"
    );
    assert!(
        fixture
            .manager
            .worktree_records()
            .expect("records")
            .iter()
            .any(|record| record.path() == other_path),
        "the unrelated slot is still registered"
    );
}

/// The same two torn registrations under the proof the plain funnel lacks —
/// no writer of the execution root is alive, which terminal finalization
/// holds (a durable `run_finished` proves every add of the run passed) and
/// the kill samplers hold once their child is reaped
/// (`WriterProof::NoWriterAlive`), and nothing that resumes: each entry that names no checkout
/// is passed over and reported, never bound by its Git-generated name and
/// never touched, and the slot's contained checkout and intent converge.
/// The two states are the ones an add leaves when killed inside its first
/// two writes: `locked` alone (opened, never written), and `locked` beside
/// an empty `gitdir` — PR10's ST-07 sampler measured both
/// (`~/pr10-evidence/r3/sampler-prefix-instrumented.log`, runs 17 and 22).
/// What is checked is the whole `.git/worktrees/` store byte for byte, an
/// unrelated populated slot's checkout, and Git's enumeration; and that the
/// plain funnel still refuses over the same store.
#[test]
fn a_torn_registration_is_passed_over_and_the_slot_converges_when_no_writer_is_alive() {
    let fixture = Fixture::created("torn-passed-over");
    let slot = fixture.task("alpha", 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &slot)
        .expect("intent");
    let path = fixture.manager.slot_path(&slot);
    let name = path
        .file_name()
        .expect("a slot path has a final component")
        .to_os_string();
    let worktrees = fixture.manager.common_git_dir.join("worktrees");
    let stale = worktrees.join(&name);
    fs::create_dir_all(&stale).expect("the admin directory the add makes first");
    fs::write(stale.join("locked"), "initializing\n").expect("the lock the add writes next");
    fs::write(stale.join("gitdir"), []).expect("the gitdir the add opened and never wrote");
    fs::create_dir_all(&path).expect("the checkout directory the add made, still empty");
    let earlier = worktrees.join("kalpha-g0");
    fs::create_dir_all(&earlier).expect("the admin directory of an earlier torn add");
    fs::write(earlier.join("locked"), []).expect("its lock, opened and never written");

    let other = fixture.add_task(&mut NoHooks, "beta", 1);
    let other_path = fixture.manager.slot_path(&other);
    fs::write(other_path.join("witness.txt"), "unrelated slot\n").expect("plant a file");
    let store_before = tree_bytes(&worktrees);
    let other_before = tree_bytes(&other_path);
    assert!(
        store_before.len() > 6,
        "the store holds the two torn entries and the unrelated slot's registration: {:?}",
        store_before.keys().collect::<Vec<_>>()
    );

    let passed_over = fixture
        .manager
        .remove_worktree_proving(&mut NoHooks, &slot, WriterProof::NoWriterAlive)
        .expect("a registration that names nothing is passed over, not refused");
    assert_eq!(
        passed_over,
        vec![earlier.clone(), stale.clone()],
        "both torn entries are reported, sorted, whichever slot left them"
    );
    assert!(!path.exists(), "the contained checkout is reclaimed");
    assert_eq!(
        tree_bytes(&worktrees),
        store_before,
        "neither torn entry nor the unrelated slot's registration was touched"
    );
    assert_eq!(tree_bytes(&other_path), other_before);
    fixture
        .manager
        .remove_intent(&mut NoHooks, &slot)
        .expect("intent removal converges");
    assert_eq!(
        fixture.manager.intents().expect("intents"),
        vec![other.clone()],
        "the torn slot's intent is gone and the unrelated slot's stands"
    );
    assert!(
        fixture
            .manager
            .worktree_records()
            .expect("Git enumerates: it lists neither torn entry")
            .iter()
            .all(|record| !record.path().ends_with("kalpha-g1")),
        "Git registers nothing for the slot"
    );

    let again = fixture
        .manager
        .remove_worktree_proving(&mut NoHooks, &slot, WriterProof::NoWriterAlive)
        .expect("idempotent");
    assert_eq!(again, passed_over, "and still reported");
    assert_eq!(tree_bytes(&worktrees), store_before);

    let error = fixture
        .manager
        .remove_worktree(&mut NoHooks, &other)
        .expect_err("without the proof the plain funnel still refuses over this store");
    let text = error.to_string();
    assert!(
        text.contains("has an empty gitdir") || text.contains("is locked and has no gitdir"),
        "the refusal names whichever torn entry the scan met first: {text}"
    );
    assert_eq!(tree_bytes(&other_path), other_before, "and changed nothing");
    let unrelated = fixture
        .manager
        .remove_worktree_proving(&mut NoHooks, &other, WriterProof::NoWriterAlive)
        .expect("the unrelated slot converges under the proof");
    assert_eq!(
        unrelated, passed_over,
        "reporting the same two torn entries"
    );
    assert!(!other_path.exists());
    assert!(
        stale.join("gitdir").exists() && earlier.join("locked").exists(),
        "the torn entries outlive every removal: Git's, or an operator's, to remove"
    );

    // The same store with both torn entries in the first shape — `locked`,
    // no `gitdir` — which the plain funnel skipped instead of refusing until
    // PR10's round 4, while the rustdoc promised one boundary for both (the
    // round-4 record lens, P2-2): the refusal names the missing file, the
    // proof passes both over, and neither is touched.
    fs::remove_file(stale.join("gitdir")).expect("the second torn entry now lacks gitdir too");
    let store_before = tree_bytes(&worktrees);
    let error = fixture
        .manager
        .remove_worktree(&mut NoHooks, &other)
        .expect_err("without the proof the plain funnel refuses a locked entry without gitdir");
    assert!(
        error.to_string().contains("is locked and has no gitdir"),
        "the refusal names the missing gitdir: {error}"
    );
    assert_eq!(tree_bytes(&worktrees), store_before, "and changed nothing");
    let both = fixture
        .manager
        .remove_worktree_proving(&mut NoHooks, &other, WriterProof::NoWriterAlive)
        .expect("under the proof both entries are passed over");
    assert_eq!(both, passed_over, "the same two, reported");
    assert_eq!(
        tree_bytes(&worktrees),
        store_before,
        "and neither is touched"
    );
}

#[test]
fn an_absent_registration_gitdir_is_already_gone_for_forced_cleanup() {
    let fixture = Fixture::created("absent-gitdir-converges");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let path = fixture.manager.slot_path(&slot);
    let admin = fixture
        .manager
        .revalidate_removal(&path)
        .expect("admin dir")
        .expect("registered");
    fs::remove_file(admin.join("gitdir")).expect("interrupt before gitdir survives");

    fixture
        .manager
        .remove_worktree(&mut NoHooks, &slot)
        .expect("missing identity metadata is forced-cleanup convergence");
    assert!(!path.exists(), "the exact contained checkout is reclaimed");
}

/// Hold the directory barriers `ledger` has of `directories` to `expected`, in
/// the order they were taken: the directory synced, the entry the barrier
/// observed, and whether that entry was there.
fn assert_barriers(
    ledger: &DurabilityLedger,
    directories: &[&Path],
    expected: &[(&Path, &Path, bool)],
    what: &str,
) {
    let records = ledger.records();
    let taken: Vec<(&Path, &Path, bool)> = records
        .iter()
        .filter(|record| record.step == DurableStep::SyncedDirectory)
        .filter(|record| directories.contains(&record.path.as_path()))
        .filter_map(|record| {
            let entry = record.entry.as_ref()?;
            Some((record.path.as_path(), entry.path.as_path(), entry.present))
        })
        .collect();
    assert_eq!(taken, expected, "{what}");
}

/// Remove `slot` with every barrier on `store` refused: what an attempt leaves
/// that deleted the registration and could not make that durable.
fn refuse_the_store_barrier(manager: &WorkspaceManager, slot: &Slot, store: &Path) {
    let _fault = crate::util::fail_barriers_at(store);
    let error = manager
        .remove_worktree(&mut NoHooks, slot)
        .expect_err("the store's barrier is refused");
    assert!(
        error.to_string().contains("injected barrier fault"),
        "the removal ends at the barrier's own error: {error}"
    );
}

/// A power loss after the intent's removal could bring a registration back
/// with no intent naming its slot, and one an interrupted add left torn then
/// stops Git's enumeration. The removal therefore syncs the store that held
/// the registration, after the deletion: the entry the barrier observed is
/// gone. The common git directory above the store is synced after it, whether
/// the store is there or gone, and once either way.
#[test]
fn a_registrations_deletion_is_made_durable_before_its_removal_returns() {
    let fixture = Fixture::created("registration-durable");
    let torn = fixture.add_task(&mut NoHooks, "alpha", 1);
    let whole = fixture.add_task(&mut NoHooks, "beta", 1);
    let common = fixture.manager.common_git_dir();
    let store = common.join("worktrees");
    tear_registration(&fixture.manager, &fixture.manager.slot_path(&torn));
    for (case, slot) in [
        ("torn", &torn),
        ("whole, and the last in the store", &whole),
    ] {
        let checkout = fixture.manager.slot_path(slot);
        let admin = store.join(checkout.file_name().expect("a checkout name"));
        assert!(admin.is_dir(), "{case}: registered under its own name");
        let mut hooks = harness().0.recording_durability();
        fixture
            .manager
            .remove_worktree(&mut hooks, slot)
            .unwrap_or_else(|error| panic!("{case}: {error}"));
        assert_barriers(
            &hooks.ledger(),
            &[&store, common],
            &[(&store, &admin, false), (common, &store, true)],
            case,
        );
        assert!(!admin.exists(), "{case}: the registration is removed");
    }
    assert!(!store.exists(), "the last removal took the emptied store");

    let mut hooks = harness().0.recording_durability();
    fixture
        .manager
        .remove_worktree(&mut hooks, &whole)
        .expect("a removal with nothing left to remove");
    let admin = store.join(
        fixture
            .manager
            .slot_path(&whole)
            .file_name()
            .expect("a checkout name"),
    );
    assert_barriers(
        &hooks.ledger(),
        &[&store, common],
        &[(&store, &admin, false), (common, &store, false)],
        "the store's own absence is synced in the common git directory",
    );
}

/// A registration already gone is not proof that the attempt which deleted it
/// made the deletion durable. A refused barrier is the removal's error, so the
/// intent stays, and every retry takes the barrier again until it holds.
#[test]
fn a_refused_registration_barrier_is_retaken_by_every_retry() {
    let fixture = Fixture::created("registration-barrier-retry");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let checkout = fixture.manager.slot_path(&slot);
    let common = fixture.manager.common_git_dir();
    let store = common.join("worktrees");
    let admin = store.join(checkout.file_name().expect("a checkout name"));
    assert!(admin.is_dir(), "registered under its own name");

    for attempt in ["the removal", "its retry, with nothing left to delete"] {
        refuse_the_store_barrier(&fixture.manager, &slot, &store);
        assert!(
            !checkout.exists() && !admin.exists() && store.is_dir(),
            "{attempt}: the checkout and its registration are gone, the store is not"
        );
    }

    let mut hooks = harness().0.recording_durability();
    fixture
        .manager
        .remove_worktree(&mut hooks, &slot)
        .expect("the barrier holds");
    assert_barriers(
        &hooks.ledger(),
        &[&store, common],
        &[(&store, &admin, false), (common, &store, true)],
        "the retry that converges took the barrier the first attempt was refused",
    );
}

/// The store a retry finds need not be the one its registration was deleted
/// from. Another removal takes away the store this one emptied, and an add
/// makes another at the same path, so a barrier on the store alone would
/// answer for a directory that never held the registration. The common git
/// directory, which held the old store, is synced after the store, and a
/// barrier refused there ends the retry as well.
#[test]
fn a_retry_over_a_store_made_again_also_syncs_the_common_git_directory() {
    let fixture = Fixture::created("registration-store-made-again");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let checkout = fixture.manager.slot_path(&slot);
    let common = fixture.manager.common_git_dir();
    let store = common.join("worktrees");
    let admin = store.join(checkout.file_name().expect("a checkout name"));
    assert!(admin.is_dir(), "registered under its own name");
    refuse_the_store_barrier(&fixture.manager, &slot, &store);
    fs::remove_dir(&store).expect("another removal takes the emptied store away");
    let beside = fixture.add_task(&mut NoHooks, "beta", 1);
    assert!(store.is_dir(), "the add made the store again");

    let fault = crate::util::fail_barriers_at(common);
    let error = fixture
        .manager
        .remove_worktree(&mut NoHooks, &slot)
        .expect_err("the common git directory's barrier is refused");
    assert!(
        error.to_string().contains("injected barrier fault"),
        "the retry ends at the barrier's own error: {error}"
    );
    drop(fault);

    let mut hooks = harness().0.recording_durability();
    fixture
        .manager
        .remove_worktree(&mut hooks, &slot)
        .expect("both barriers hold");
    assert_barriers(
        &hooks.ledger(),
        &[&store, common],
        &[(&store, &admin, false), (common, &store, true)],
        "the store as it is now, and then the directory that held the old one",
    );
    let beside = fixture.manager.slot_path(&beside);
    assert!(
        beside.is_dir()
            && store
                .join(beside.file_name().expect("a checkout name"))
                .is_dir(),
        "the other checkout and its registration are untouched"
    );
}

/// A retry whose registration an earlier attempt deleted binds nothing, and a
/// barrier taken through a link would answer for the directory it names. A
/// link planted at the store since the manager was derived therefore refuses
/// the retry, before its scan or at its `Before` hook, as it refuses a removal
/// that bound its registration
/// ([`a_store_linked_after_derive_refuses_the_removal_at_the_link`]). With the
/// real store back, the retry takes its barrier there.
#[test]
fn a_retry_with_no_registration_left_refuses_a_store_linked_after_derive() {
    let fixture = Fixture::created("registration-gone-store-linked");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let checkout = fixture.manager.slot_path(&slot);
    let common = fixture.manager.common_git_dir();
    let store = common.join("worktrees");
    let admin = store.join(checkout.file_name().expect("a checkout name"));
    assert!(admin.is_dir(), "registered under its own name");
    refuse_the_store_barrier(&fixture.manager, &slot, &store);
    let moved = store.with_extension("moved-away");
    let victim = fixture.root.join("victim");
    fs::create_dir(&victim).expect("another directory");
    let exchange = || {
        fs::rename(&store, &moved).expect("move the real store aside");
        plant_directory_link(&victim, &store);
    };
    for at_hook in [true, false] {
        let result = if at_hook {
            let mut hooks = AtPhase::new(slot.remove_site(), HookPhase::Before, exchange);
            fixture.manager.remove_worktree(&mut hooks, &slot)
        } else {
            exchange();
            fixture.manager.remove_worktree(&mut NoHooks, &slot)
        };
        let error = result.expect_err("a link at the store refuses the retry");
        let message = refusal_of(&error);
        assert!(
            message.contains("symlink or reparse point")
                && message.contains(&store.display().to_string()),
            "at the hook {at_hook}: the refusal names the link: {message}"
        );
        super::fixture::unlink_directory(&store);
        fs::rename(&moved, &store).expect("the real store back");
    }

    let mut hooks = harness().0.recording_durability();
    fixture
        .manager
        .remove_worktree(&mut hooks, &slot)
        .expect("the real store takes the barrier");
    assert_barriers(
        &hooks.ledger(),
        &[&store, common],
        &[(&store, &admin, false), (common, &store, true)],
        "the retry that converges",
    );
}

/// The same retry where the store was a link when the manager was derived. The
/// registration was deleted below the pinned target, so a store that is no
/// longer that link refuses the retry, and the barrier is taken on the target
/// itself, whose link is not this removal's to take away.
///
/// A resume derives its manager over the link as it is then. One pointed
/// elsewhere since the refused barrier names a store that never held the
/// registration, so the removal ends only with the barrier of the common git
/// directory, which holds the link. Finalization takes the same three barriers
/// before the execution root goes, and one refused, or a store that was lost,
/// keeps the root.
///
/// **Admission.** As for T-PIN-2: the registration is made in this process,
/// which inherits nothing, and the manager is derived and every removal made
/// in a [`pinned_store_retry_child`] that inherits the run's canonical common
/// directory as an absolute `GIT_COMMON_DIR`.
#[test]
fn a_retry_with_no_registration_left_refuses_a_pinned_store_that_was_lost() {
    let fixture = Fixture::created("pin-retry");
    fixture.add_task(&mut NoHooks, "alpha", 1);
    link_store_to(&fixture, &fixture.root.join("pinned"));
    let outcome = run_pin_child("pinned_store_retry_child", &fixture, "pin-retry", &[]);
    report_cases(&[("pin-retry".to_owned(), outcome)]);
}

/// The child of [`a_retry_with_no_registration_left_refuses_a_pinned_store_that_was_lost`],
/// over the store its parent linked: each loss of the store, made at the
/// retry's `Before` hook and before its scan, then a manager derived over a
/// link that names another directory, then the retry with the link back, and
/// last the execution root's removal.
#[test]
#[ignore = "linked child of the pinned-store tests"]
fn pinned_store_retry_child() {
    let handed = PinChild::handed();
    handed.case_of([("pin-retry", ())]);
    let manager = handed.derive("derive the manager over the linked store");
    let slot = Slot::Task {
        key: "alpha".to_owned(),
        generation: 1,
    };
    let checkout = manager.slot_path(&slot);
    let common = manager.common_git_dir();
    let store = common.join("worktrees");
    let target = pinned_target(&handed.root.join("pinned"));
    let above = target.parent().expect("the directory above the target");
    let admin = target.join(checkout.file_name().expect("a checkout name"));
    assert!(admin.is_dir(), "registered below the target");
    refuse_the_store_barrier(&manager, &slot, &target);
    assert!(
        !checkout.exists() && !admin.exists(),
        "the checkout and its registration are gone"
    );
    let substitute = handed.root.join("substitute");
    fs::create_dir(&substitute).expect("another directory");
    for (loss, found) in [
        (StoreLoss::Repointed, "now resolves to"),
        (
            StoreLoss::PlainDirectory,
            "is now a plain directory, not a link",
        ),
        (StoreLoss::Removed, "is gone"),
    ] {
        let lose = || {
            super::fixture::unlink_directory(&store);
            match loss {
                StoreLoss::Removed => {}
                StoreLoss::PlainDirectory => {
                    fs::create_dir(&store).expect("a plain directory at the store");
                }
                StoreLoss::Repointed => plant_directory_link(&substitute, &store),
            }
        };
        for at_hook in [true, false] {
            let result = if at_hook {
                let mut hooks = AtPhase::new(slot.remove_site(), HookPhase::Before, lose);
                manager.remove_worktree(&mut hooks, &slot)
            } else {
                lose();
                manager.remove_worktree(&mut NoHooks, &slot)
            };
            let error = result.expect_err("a lost store refuses the retry");
            let message = refusal_of(&error);
            assert!(
                message.contains("when this run's manager was derived") && message.contains(found),
                "{loss:?}, at the hook {at_hook}: the refusal names the loss: {message}"
            );
            match loss {
                StoreLoss::Removed => {}
                StoreLoss::PlainDirectory => fs::remove_dir(&store).expect("the directory gone"),
                StoreLoss::Repointed => super::fixture::unlink_directory(&store),
            }
            plant_directory_link(&target, &store);
        }
    }

    super::fixture::unlink_directory(&store);
    plant_directory_link(&substitute, &store);
    let resumed = handed.derive("derive a manager over the link pointed elsewhere");
    let elsewhere = pinned_target(&substitute);
    let beside = elsewhere.parent().expect("the directory above it");
    let entry = elsewhere.join(checkout.file_name().expect("a checkout name"));
    let fault = crate::util::fail_barriers_at(common);
    let error = resumed
        .remove_worktree(&mut NoHooks, &slot)
        .expect_err("the barrier of the directory that holds the link is refused");
    assert!(
        error.to_string().contains("injected barrier fault"),
        "the resume's removal ends at the barrier's own error: {error}"
    );
    drop(fault);
    let mut hooks = harness().0.recording_durability();
    resumed
        .remove_worktree(&mut hooks, &slot)
        .expect("all three barriers hold");
    assert_barriers(
        &hooks.ledger(),
        &[&elsewhere, beside, &store, common],
        &[
            (&elsewhere, &entry, false),
            (beside, &elsewhere, true),
            (common, &store, true),
        ],
        "a resume over a link pointed elsewhere",
    );
    super::fixture::unlink_directory(&store);
    plant_directory_link(&target, &store);

    let mut hooks = harness().0.recording_durability();
    manager
        .remove_worktree(&mut hooks, &slot)
        .expect("the pinned store takes the barrier");
    assert_barriers(
        &hooks.ledger(),
        &[&target, above, &store, common],
        &[
            (&target, &admin, false),
            (above, &target, true),
            (common, &store, true),
        ],
        "the retry that converges",
    );
    assert_pinned_link(&store, &target, "the retry that converges");

    manager
        .remove_intent(&mut NoHooks, &slot)
        .expect("the slot's intent");
    for refused in [target.as_path(), above, common] {
        let _fault = crate::util::fail_barriers_at(refused);
        let error = remove_root_as_finalization_does(&manager, &mut NoHooks)
            .expect_err("a refused barrier refuses the root's removal");
        assert!(
            error.to_string().contains("injected barrier fault"),
            "refused at {}: {error}",
            refused.display()
        );
        assert_root_stands(&manager, "a refused barrier");
    }
    for (loss, leads_to) in [
        (StoreLoss::Repointed, Some(elsewhere.as_path())),
        (StoreLoss::PlainDirectory, Some(store.as_path())),
        (StoreLoss::Removed, None),
    ] {
        super::fixture::unlink_directory(&store);
        match loss {
            StoreLoss::Removed => {}
            StoreLoss::PlainDirectory => {
                fs::create_dir(&store).expect("a plain directory at the store");
            }
            StoreLoss::Repointed => plant_directory_link(&substitute, &store),
        }
        let error = remove_root_as_finalization_does(&manager, &mut NoHooks)
            .expect_err("a lost store refuses the root's removal");
        match leads_to {
            Some(leads_to) => {
                let message = refusal_of(&error);
                assert!(
                    message.contains("when this run's manager was derived")
                        && message.contains(&format!("now leads to {}", leads_to.display())),
                    "{loss:?}: the refusal names the loss: {message}"
                );
            }
            None => assert!(
                matches!(
                    &error,
                    UpstrokeError::Io { path, source }
                        if *path == store && source.kind() == std::io::ErrorKind::NotFound
                ),
                "{loss:?}: the store's name is what is missing: {error}"
            ),
        }
        assert_root_stands(&manager, &format!("{loss:?}"));
        match loss {
            StoreLoss::Removed => {}
            StoreLoss::PlainDirectory => fs::remove_dir(&store).expect("the directory gone"),
            StoreLoss::Repointed => super::fixture::unlink_directory(&store),
        }
        plant_directory_link(&target, &store);
    }

    let mut hooks = harness().0.recording_durability();
    assert!(
        remove_root_as_finalization_does(&manager, &mut hooks).expect("all three barriers hold"),
        "the root is removed"
    );
    assert_eq!(
        synced_directories(&hooks.ledger()),
        [target.as_path(), above, common],
        "the root's removal over a pinned store"
    );
    assert_pinned_link(&store, &target, "the root's removal");
}

/// A pinned store can be another repository's own, and that repository's Git
/// removes it once it is empty. The link then names nothing, and no
/// registration is left behind it, whichever it was. The slot whose
/// registration went with it converges and the execution root goes, both with
/// the manager derived before the store went and with one a resume derives over
/// the link as it is now. What is left to sync is the directory above the place
/// the link names, if that is there, and the common git directory. That holds
/// however the link spells the place, and for a manager that pinned the store
/// also once the link was pointed elsewhere.
///
/// **Admission.** As for
/// [`a_retry_with_no_registration_left_refuses_a_pinned_store_that_was_lost`],
/// in a [`store_gone_behind_its_link_child`].
#[test]
fn a_store_that_is_gone_behind_its_link_refuses_neither_a_slot_nor_the_root() {
    let fixture = Fixture::created("pin-gone");
    fixture.add_task(&mut NoHooks, "alpha", 1);
    let other = fixture.root.join("other");
    fs::create_dir(&other).expect("the other repository's git directory");
    link_store_to(&fixture, &other.join("worktrees"));
    let outcome = run_pin_child(
        "store_gone_behind_its_link_child",
        &fixture,
        "pin-gone",
        &[],
    );
    report_cases(&[("pin-gone".to_owned(), outcome)]);
}

/// The child of [`a_store_that_is_gone_behind_its_link_refuses_neither_a_slot_nor_the_root`],
/// over the store its parent linked: the registration is deleted with its
/// barrier refused, the emptied store goes, and later the directory above it.
/// The link is then made again in other words, and last pointed elsewhere.
#[test]
#[ignore = "linked child of the pinned-store tests"]
fn store_gone_behind_its_link_child() {
    let handed = PinChild::handed();
    handed.case_of([("pin-gone", ())]);
    let pinned = handed.derive("derive the manager over the linked store");
    let slot = Slot::Task {
        key: "alpha".to_owned(),
        generation: 1,
    };
    let checkout = pinned.slot_path(&slot);
    let common = pinned.common_git_dir();
    let store = common.join("worktrees");
    let target = pinned_target(&handed.root.join("other").join("worktrees"));
    let above = target.parent().expect("the directory above the target");
    let admin = target.join(checkout.file_name().expect("a checkout name"));
    assert!(admin.is_dir(), "registered below the target");
    refuse_the_store_barrier(&pinned, &slot, &target);
    fs::remove_dir(&target).expect("the other repository removes the store it emptied");
    let resumed = handed.derive("derive a manager over the link that names nothing");

    for above_is_there in [true, false] {
        if !above_is_there {
            fs::remove_dir(above).expect("the directory above the store goes too");
        }
        for (derived, manager) in [("before", &pinned), ("after", &resumed)] {
            let case = format!("derived {derived} the store went, above it {above_is_there}");
            assert_removals_over_a_gone_store(manager, &slot, &target, &case);
        }
    }

    let linked_as = |names: &Path| {
        fs::create_dir_all(&target).expect("the store is there again");
        super::fixture::unlink_directory(&store);
        plant_directory_link(names, &store);
        let pinned = handed.derive("derive the manager over the link made again");
        fs::remove_dir(&target).expect("the store goes again");
        pinned
    };
    fs::create_dir_all(&target).expect("a store to link again");

    // The link names a second link, with a separator at the end of its name.
    #[cfg(unix)]
    {
        let second = handed.root.join("second");
        plant_directory_link(&target, &second);
        let pinned = linked_as(&second.join(""));
        let resumed = handed.derive("derive a manager over two links that name nothing");
        for (derived, manager) in [("before", &pinned), ("after", &resumed)] {
            let case = format!("two links, derived {derived} the store went");
            assert_removals_over_a_gone_store(manager, &slot, &target, &case);
        }
        fs::create_dir_all(&target).expect("a store to link again");
    }

    // The link names the store in another case than the one it was made in,
    // which the pinned target has. Not every file system finds it that way.
    let other_case = target.with_file_name("WORKTREES");
    if cfg!(windows) {
        assert!(other_case.is_dir(), "Windows finds a name in either case");
    }
    if other_case.is_dir() {
        let pinned = linked_as(&other_case);
        assert_removals_over_a_gone_store(&pinned, &slot, &target, "a link in another case");
        fs::create_dir_all(&target).expect("the pinned store is there");
    }

    // A link pointed elsewhere since the manager was derived is another store to
    // it, also where nothing is behind that link either: the store it pinned is
    // still there. Once that has gone too, it is gone wherever the link points.
    let elsewhere = handed.root.join("elsewhere");
    fs::create_dir(&elsewhere).expect("another directory");
    super::fixture::unlink_directory(&store);
    plant_directory_link(&elsewhere, &store);
    fs::remove_dir(&elsewhere).expect("nothing is behind the link pointed elsewhere");
    let error = pinned
        .remove_worktree(&mut NoHooks, &slot)
        .expect_err("a link pointed elsewhere refuses the slot's retry");
    let message = refusal_of(&error);
    assert!(
        message.contains("when this run's manager was derived")
            && message.contains("no longer resolves"),
        "the refusal names the loss: {message}"
    );
    pinned
        .create_execution_root(&mut NoHooks)
        .expect("a root to remove");
    remove_root_as_finalization_does(&pinned, &mut NoHooks)
        .expect_err("a link pointed elsewhere refuses the root's removal");
    assert!(pinned.execution_root().is_dir(), "the root stands");

    fs::remove_dir(&target).expect("the pinned store goes as well");
    assert_removals_over_a_gone_store(&pinned, &slot, &target, "a link pointed elsewhere");
}

/// The retry of `slot`'s removal and the execution root's removal both converge
/// over a store at `target` that is gone behind its link: the barriers fall to
/// the directory above it, if that is there, and to the common git directory,
/// and the link is left alone.
fn assert_removals_over_a_gone_store(
    manager: &WorkspaceManager,
    slot: &Slot,
    target: &Path,
    case: &str,
) {
    let checkout = manager.slot_path(slot);
    let admin = target.join(checkout.file_name().expect("a checkout name"));
    let above = target.parent().expect("the directory above the target");
    let common = manager.common_git_dir();
    let store = common.join("worktrees");
    manager
        .create_execution_root(&mut NoHooks)
        .unwrap_or_else(|error| panic!("{case}: a root to remove: {error}"));

    let mut hooks = harness().0.recording_durability();
    manager
        .remove_worktree(&mut hooks, slot)
        .unwrap_or_else(|error| panic!("{case}: the slot's retry: {error}"));
    assert_barriers(
        &hooks.ledger(),
        &[target, above, &store, common],
        &[
            (target, &admin, false),
            (above, target, false),
            (common, &store, true),
        ],
        case,
    );
    manager
        .remove_intent(&mut NoHooks, slot)
        .unwrap_or_else(|error| panic!("{case}: the slot's intent: {error}"));

    let mut hooks = harness().0.recording_durability();
    let removed = remove_root_as_finalization_does(manager, &mut hooks)
        .unwrap_or_else(|error| panic!("{case}: the root's removal: {error}"));
    assert!(
        removed && !manager.execution_root().exists(),
        "{case}: the root is removed"
    );
    let expected = if above.is_dir() {
        vec![above, common]
    } else {
        vec![common]
    };
    assert_eq!(synced_directories(&hooks.ledger()), expected, "{case}");
    assert!(
        fs::symlink_metadata(&store).is_ok_and(|link| is_reparse_point(&link)),
        "{case}: the operator's link is left alone"
    );
}

/// A registration another process removes between this removal's scan and its
/// own deletion is taken as gone, and its store is synced all the same: that
/// process need not have made the deletion durable.
#[test]
fn a_registration_that_vanishes_after_the_scan_still_has_its_store_synced() {
    let fixture = Fixture::created("registration-vanishes");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let checkout = fixture.manager.slot_path(&slot);
    let store = fixture.manager.common_git_dir().join("worktrees");
    let admin = store.join(checkout.file_name().expect("a checkout name"));
    assert!(admin.is_dir(), "registered under its own name");
    let _fault = crate::util::fail_barriers_at(&store);
    let mut hooks = AtPhase::new(slot.remove_site(), HookPhase::Before, || {
        fs::remove_dir_all(&admin).expect("another process removes the registration");
    });

    let error = fixture
        .manager
        .remove_worktree(&mut hooks, &slot)
        .expect_err("the store's barrier is refused");
    assert!(
        error.to_string().contains("injected barrier fault"),
        "the removal ends at the barrier's own error: {error}"
    );
    assert!(
        !checkout.exists() && !admin.exists() && store.is_dir(),
        "the checkout and its registration are gone, the store is not"
    );
}

/// The wait a store's barriers take on Windows, driven on every platform. An
/// attempt refused with either error of a handle that is still closing is made
/// again, and its answer is returned; any other error is returned at once; and
/// a refusal that stays is returned as the last attempt had it, after the whole
/// budget. The seam the Windows test acts through is called once per refusal.
#[test]
fn barriers_refused_by_a_closing_handle_are_taken_again_within_the_budget() {
    let refused = |attempt: u32, source: std::io::Error| UpstrokeError::Io {
        path: PathBuf::from(format!("attempt-{attempt}")),
        source,
    };
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let _observing = super::fixture::observe_refused_barriers(Box::new({
        let seen = std::rc::Rc::clone(&seen);
        move |attempt| seen.borrow_mut().push(attempt)
    }));

    for code in [5, 32] {
        let mut made = 0;
        let answer = repeat_while_a_handle_closes(|| {
            made += 1;
            if made < 3 {
                Err(refused(made, std::io::Error::from_raw_os_error(code)))
            } else {
                Ok(made)
            }
        });
        assert_eq!(
            answer.expect("the third attempt answers"),
            3,
            "error {code}"
        );
        assert_eq!(seen.take(), [1, 2], "error {code}");
    }

    for source in [
        std::io::Error::from(std::io::ErrorKind::NotFound),
        std::io::Error::other("no error of the operating system"),
    ] {
        let (kind, mut source, mut made) = (source.kind(), Some(source), 0);
        let error = repeat_while_a_handle_closes::<()>(|| {
            made += 1;
            Err(refused(made, source.take().expect("one attempt is made")))
        })
        .expect_err("it is not waited out");
        assert!(
            matches!(&error, UpstrokeError::Io { source, .. } if source.kind() == kind),
            "it is returned as it is: {error}"
        );
        assert_eq!((made, seen.take()), (1, Vec::new()), "{kind:?}");
    }

    let mut made = 0;
    let error = repeat_while_a_handle_closes::<()>(|| {
        made += 1;
        Err(refused(made, std::io::Error::from_raw_os_error(5)))
    })
    .expect_err("a refusal that stays is returned");
    assert_eq!(made, ATTEMPTS, "after the whole budget");
    assert_eq!(seen.take(), (1..=ATTEMPTS).collect::<Vec<_>>());
    assert!(
        matches!(
            &error,
            UpstrokeError::Io { path, source }
                if source.raw_os_error() == Some(5)
                    && path == Path::new(&format!("attempt-{ATTEMPTS}"))
        ),
        "the last attempt's own error: {error}"
    );
}

/// Remove the empty `directory` and keep the handle that removed it: the name
/// stays, delete-pending, until the handle is dropped. The technique is
/// `runner::container::tests::windows_posix_delete_pending`'s.
#[cfg(windows)]
fn hold_delete_pending(directory: &Path) -> fs::File {
    use std::os::windows::fs::OpenOptionsExt as _;
    use std::os::windows::io::AsRawHandle as _;

    use windows_sys::Win32::Foundation::ERROR_ACCESS_DENIED;
    use windows_sys::Win32::Storage::FileSystem::{
        DELETE, FILE_DISPOSITION_FLAG_DELETE, FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
        FILE_DISPOSITION_INFO_EX, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FileDispositionInfoEx,
        SetFileInformationByHandle,
    };

    let handle = fs::OpenOptions::new()
        .access_mode(DELETE)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(directory)
        .expect("open the directory for deletion");
    let disposition = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_FLAG_DELETE | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
    };
    let size = u32::try_from(size_of::<FILE_DISPOSITION_INFO_EX>()).expect("a small struct");
    // SAFETY: `handle` is open for the duration of the call, `disposition` is a
    // fully initialised `FILE_DISPOSITION_INFO_EX` and `size` is its size, which
    // is the contract `FileDispositionInfoEx` documents.
    let set = unsafe {
        SetFileInformationByHandle(
            handle.as_raw_handle(),
            FileDispositionInfoEx,
            (&raw const disposition).cast(),
            size,
        )
    };
    assert_ne!(
        set,
        0,
        "mark the directory delete-pending: {}",
        std::io::Error::last_os_error()
    );
    let premise = crate::util::fsync_dir(directory)
        .expect_err("premise: a delete-pending directory refuses the barrier");
    assert_eq!(
        premise.raw_os_error(),
        Some(ERROR_ACCESS_DENIED as i32),
        "premise: the kernel answers with error 5: {premise}"
    );
    handle
}

/// Observes a removal at every phase and keeps the barriers it takes.
#[cfg(windows)]
struct KeepingBarriers<'a>(&'a mut dyn EffectHooks, DurabilityLedger);

#[cfg(windows)]
impl EffectHooks for KeepingBarriers<'_> {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        self.0.phase(site, phase)
    }

    fn durability_ledger(&self) -> DurabilityLedger {
        self.1.clone()
    }

    fn refusal_cause(&self) -> Option<String> {
        self.0.refusal_cause()
    }
}

/// On Windows a directory another process is removing refuses every open until
/// that process's handle closes. A removal meets the registration store like
/// that when it syncs it, since any removal of the repository takes the store
/// away when it emptied it.
///
/// Three removals take the store's barriers: one with its registration bound,
/// one with none left, and the root's at finalization. Each meets here a store
/// that is delete-pending. Released after the first refusal, the barriers are
/// taken again, the store counts as absent, and the removal passes. Held
/// throughout, the removal ends at the kernel's own error after the whole budget
/// with whatever names the slot still there, or with the root, and passes once
/// the handle has closed. Which attempt runs against which state is decided by
/// the seam between two attempts and by no clock.
#[cfg(windows)]
#[test]
fn a_store_another_removal_is_deleting_is_waited_for_by_every_removal_that_syncs_it() {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION};

    assert_eq!(
        A_HANDLE_CLOSES,
        [ERROR_ACCESS_DENIED as i32, ERROR_SHARING_VIOLATION as i32]
    );
    for released in [true, false] {
        let fixture = Fixture::created(&format!("store-being-deleted-{released}"));
        let manager = &fixture.manager;
        let common = manager.common_git_dir();
        let store = common.join("worktrees");
        let slot = fixture.task("alpha", 1);
        let tracked = add_tracked(&fixture, manager, &slot);

        let held: Rc<RefCell<Option<fs::File>>> = Rc::default();
        let refusals = Rc::new(Cell::new(0));
        let _observing = super::fixture::observe_refused_barriers(Box::new({
            let (held, refusals) = (Rc::clone(&held), Rc::clone(&refusals));
            move |attempt| {
                refusals.set(attempt);
                if released {
                    drop(held.take());
                }
            }
        }));
        // The removal's answer, and the barriers of one that passed: the store
        // is observed absent by the barrier of the directory above it.
        let settle =
            |place: &str, outcome: Result<(), UpstrokeError>, ledger: &DurabilityLedger| {
                if released {
                    outcome.unwrap_or_else(|error| {
                        panic!("{place}: it does not wait for the store to go: {error}")
                    });
                    assert_eq!(refusals.replace(0), 1, "{place}: refused once");
                    let records = ledger.records();
                    let last = records.last().expect("the barriers are recorded");
                    assert_eq!(last.path, common, "{place}: the last barrier");
                    if let Some(entry) = &last.entry {
                        assert_eq!((&entry.path, entry.present), (&store, false), "{place}");
                    }
                } else {
                    let error = outcome.expect_err("the store refuses throughout");
                    assert!(
                        matches!(
                            &error,
                            UpstrokeError::Io { source, .. }
                                if source.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32)
                        ),
                        "{place}: it ends at the kernel's own error: {error}"
                    );
                    assert_eq!(refusals.replace(0), ATTEMPTS, "{place}: the whole budget");
                    assert!(held.take().is_some(), "{place}: the store was held");
                }
                assert!(!store.exists(), "{place}: the store goes with its handle");
            };

        let removals = super::fixture::observe_removal_attempts(Box::new({
            let (held, admin, store) = (Rc::clone(&held), tracked.admin.clone(), store.clone());
            move |_| {
                if admin.try_exists().is_ok_and(|there| !there) && held.borrow().is_none() {
                    held.replace(Some(hold_delete_pending(&store)));
                }
            }
        }));
        let ledger = DurabilityLedger::recording();
        let outcome =
            manager.remove_worktree(&mut KeepingBarriers(&mut NoHooks, ledger.clone()), &slot);
        drop(removals);
        settle("a bound registration", outcome, &ledger);
        assert!(
            !tracked.checkout.exists() && !tracked.admin.exists() && tracked.intent.exists(),
            "the checkout and its registration are gone, the intent is not"
        );

        let make_and_hold = || {
            create_dir(&store);
            held.replace(Some(hold_delete_pending(&store)));
        };
        let ledger = DurabilityLedger::recording();
        let outcome = manager.remove_worktree(
            &mut KeepingBarriers(
                &mut AtPhase::new(slot.remove_site(), HookPhase::Before, make_and_hold),
                ledger.clone(),
            ),
            &slot,
        );
        settle("no registration left", outcome, &ledger);
        assert!(tracked.intent.exists(), "the intent stays");
        manager
            .remove_worktree(&mut NoHooks, &slot)
            .expect("the next attempt converges");
        manager
            .remove_intent(&mut NoHooks, &slot)
            .expect("and its intent goes");

        let ledger = DurabilityLedger::recording();
        let outcome = remove_root_as_finalization_does(
            manager,
            &mut KeepingBarriers(
                &mut AtPhase::new(
                    EffectSiteId::Worktree(WorktreeSite::RemoveExecutionRoot),
                    HookPhase::Before,
                    make_and_hold,
                ),
                ledger.clone(),
            ),
        );
        settle("the root's removal", outcome.map(|_| ()), &ledger);
        assert_eq!(
            manager.execution_root().exists(),
            !released,
            "the root goes only when the store's barriers held"
        );
        if !released {
            assert_root_stands(manager, "a store held throughout");
            assert!(
                remove_root_as_finalization_does(manager, &mut NoHooks)
                    .expect("the next attempt converges"),
                "the root is removed"
            );
        }
    }
}

/// A `gitdir` that names no checkout refuses the removal whether or not a
/// writer may be alive, before anything is deleted: unlike an empty one, no
/// interrupted add is known to leave it, and nothing says which checkout it
/// was to name. One the scan cannot read refuses too, rather than being
/// skipped as a registration of nothing.
#[test]
fn a_gitdir_that_cannot_be_read_as_a_checkout_refuses_under_either_proof() {
    for proof in [WriterProof::Unknown, WriterProof::NoWriterAlive] {
        for (case, expected) in [("partial", "gitdir"), ("directory", "failed to read")] {
            let fixture = Fixture::created(&format!("gitdir-{case}"));
            let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
            let other = fixture.add_task(&mut NoHooks, "beta", 1);
            let path = fixture.manager.slot_path(&slot);
            let store = fixture.manager.common_git_dir().join("worktrees");
            let gitdir = store
                .join(path.file_name().expect("a checkout name"))
                .join("gitdir");
            let whole = fs::read(&gitdir).expect("the gitdir the add wrote");
            fs::remove_file(&gitdir).expect("its removal");
            if case == "partial" {
                fs::write(&gitdir, &whole[..whole.len() - 3]).expect("its text cut short");
            } else {
                fs::create_dir(&gitdir).expect("a gitdir no read answers");
            }
            let snapshot = || {
                (
                    tree_bytes(&store),
                    tree_bytes(&path),
                    tree_bytes(&fixture.manager.slot_path(&other)),
                )
            };
            let before = snapshot();
            let manager = &fixture.manager;
            for removed in [&slot, &other] {
                let slots = manager.remove_worktree_proving(&mut NoHooks, removed, proof);
                // This one lists no instance first, so what refuses it is the
                // scan that binds a registration, and not the listing.
                let own = Some(&manager.tag);
                let instances = manager.remove_instance_proving(&mut NoHooks, removed, own, proof);
                for message in [
                    registry_refusal(slots, case),
                    registry_refusal(instances, case),
                ] {
                    assert!(message.contains(expected), "{case}: {message}");
                }
            }
            assert_eq!(snapshot(), before, "{case}: nothing was deleted");
        }
    }
}

/// A `gitdir` holding path bytes that are not UTF-8 binds its slot like any
/// other, so a torn registration under such a path is removed with its
/// checkout. Skipped where the filesystem refuses the name with `EILSEQ`, as
/// `an_absent_add_target_in_a_byte_named_repository_still_classifies` is.
#[cfg(unix)]
#[test]
fn a_torn_registration_whose_gitdir_is_not_utf8_is_bound_and_removed() {
    use std::os::unix::ffi::OsStringExt as _;
    let fixture = Fixture::created("gitdir-not-utf8");
    let private = fixture
        .root
        .join(std::ffi::OsString::from_vec(b"private-\xff".to_vec()));
    match fs::create_dir(&private) {
        Ok(()) => {}
        Err(error) if error.raw_os_error() == Some(libc::EILSEQ) => {
            eprintln!("skipped: this filesystem refuses a name that is not UTF-8: {error}");
            return;
        }
        Err(error) => panic!("a private directory UTF-8 cannot spell: {error}"),
    }
    let manager =
        WorkspaceManager::derive(&fixture.base, &private, super::fixture::RUN_ID, "inc-1")
            .expect("a manager over the byte-named private root");
    manager
        .create_execution_root(&mut NoHooks)
        .expect("its execution root");
    let slot = fixture.task("alpha", 1);
    manager
        .write_intent(&mut NoHooks, &slot)
        .expect("the intent");
    let checkout = manager
        .add_worktree(&mut NoHooks, &slot, &fixture.head)
        .expect("Git adds at the byte-named path");
    let admin = tear_registration(&manager, &checkout);
    let gitdir = fs::read(admin.join("gitdir")).expect("the registration's gitdir");
    assert!(
        std::str::from_utf8(&gitdir).is_err(),
        "Git wrote the path's own bytes"
    );

    manager
        .remove_worktree(&mut NoHooks, &slot)
        .expect("the registration is bound from its bytes");
    assert!(
        !checkout.exists() && !admin.exists(),
        "the checkout and its torn registration are removed"
    );
}

/// T-C3-1, #329's pinned refusal changed by closure 3: the store moved aside,
/// the target populated with a `.git` naming the absent store's entry. At C the
/// removal refuses with the checkout kept, and every resume's finalization
/// with it; under F the scan binds nothing for it, the checkout is removed and
/// nothing of the store is touched.
#[test]
fn a_missing_stored_worktree_directory_converges_removing_only_the_checkout() {
    let fixture = Fixture::created("missing-worktrees-store");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let path = fixture.manager.slot_path(&slot);
    let admin = fixture
        .manager
        .revalidate_removal(&path)
        .expect("admin dir")
        .expect("registered");
    let worktrees = admin.parent().expect("worktrees directory").to_path_buf();
    let moved = fixture.root.join("stored-worktrees-moved");
    fs::rename(&worktrees, &moved).expect("move the stored metadata");
    let store_before = tree_bytes(&moved);

    let removed = fixture.manager.remove_worktree(&mut NoHooks, &slot);
    let outcome = match removed {
        Ok(()) if !path.exists() => Ok(()),
        Ok(()) => Err("the removal answered Ok and left the checkout".to_owned()),
        Err(error) => Err(format!("the removal refused, the checkout kept: {error}")),
    };
    report_cases(&[("the store absent".to_owned(), outcome)]);
    assert!(!worktrees.exists(), "no store was made");
    assert_eq!(
        tree_bytes(&moved),
        store_before,
        "nothing of the store is touched"
    );
}

#[test]
fn a_registration_rebound_after_validation_keeps_its_admin_state() {
    struct RebindAtBefore {
        gitdir: PathBuf,
        replacement: PathBuf,
    }

    impl EffectHooks for RebindAtBefore {
        fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
            if site == EffectSiteId::Worktree(WorktreeSite::Remove) && phase == HookPhase::Before {
                fs::write(&self.gitdir, format!("{}\n", self.replacement.display()))
                    .expect("replace the registration identity");
            }
            Injection::Proceed
        }

        fn refusal_cause(&self) -> Option<String> {
            None
        }
    }

    let fixture = Fixture::created("admin-rebound");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let path = fixture.manager.slot_path(&slot);
    let admin = fixture
        .manager
        .revalidate_removal(&path)
        .expect("admin dir")
        .expect("registered");
    let locked = admin.join("locked");
    fs::write(&locked, "do not remove\n").expect("replacement state");
    let other = fixture.root.join("other").join(".git");
    let mut hooks = RebindAtBefore {
        gitdir: admin.join("gitdir"),
        replacement: other,
    };

    fixture
        .manager
        .remove_worktree(&mut hooks, &slot)
        .expect_err("changed identity refuses");
    assert!(locked.exists(), "identity is rechecked before lock removal");
    assert!(admin.exists(), "identity is rechecked before admin removal");
}

// The three `registration_gitdir_*` unit tests that stood here are gone. They
// drove `parsers::registration_checkout` — a `pub(super)` helper of a *sibling*
// child, reached from this file through `use super::*` — and every claim they
// made is made again, and more strongly, by that child's own module tests:
//
// * absolute-and-normalized, by `registration_checkout_names_the_row_a_gitdir_
//   falls_into`, which asserts *which* row each shape falls into rather than
//   only that it refused, over six shapes rather than two;
// * the Windows non-UTF-8 refusal, by `a_registration_that_is_not_utf8_is_
//   refused_with_its_offset`, which also asserts the byte offset;
// * the Unix byte-preserving decode, by `a_registration_keeps_every_path_byte_
//   on_unix`, which is the same assertion.
//
// The normalized-path one was worse than redundant: it spelt its fixture
// `Path::new("/repository/.git/worktrees/example")` and `b"/absolute/../…"`,
// and on Windows neither is absolute — `Path::is_absolute` wants a prefix — so
// the guest reached the "rooted but not absolute" arm and never the
// normalization check the test is named for. The sibling's fixtures route
// through its `absolute()` helper, which prepends `C:` on Windows, and are
// therefore about what they say on both platforms.
//
// What this file keeps is the composition: `a_relative_registration_still_binds_
// its_checkout` and the removal tests below drive the same decoder through the
// public primitives against a real repository, which is what a suite at this
// level is for.

/// Build the state a killed `git worktree add` leaves: the registration
/// exists and Git still holds its `initializing` lock.
fn register_unpopulated(fixture: &Fixture, path: &Path) {
    git(
        &fixture.base,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            &path.to_string_lossy(),
            &fixture.head,
        ],
    );
    let admin = fixture
        .manager
        .revalidate_removal(path)
        .expect("admin dir")
        .expect("the worktree is registered");
    fs::write(admin.join("locked"), "initializing\n").expect("hold the initializing lock");
    fs::remove_dir_all(path).expect("un-populate the checkout");
}

/// R7 (#329's record, §9.14): a sibling snapshot whose checkout cannot be read,
/// as a Windows checkout whose deletion is pending cannot. On `test (winguest)`
/// `hooks_and_worktree_helpers::concurrent_snapshot_adds_and_removals_on_one_repository_never_fail`
/// failed once, "adding k3-g0-a16-gates: failed to read
/// …\snapshots\k1-g0-a16-gates: Access is denied. (os error 5)": the add's
/// gate resolved every path the worktree list named after the list's access
/// had returned, and Windows answers `ERROR_ACCESS_DENIED` to an open of a
/// directory another removal has deleted while a handle on it is still open.
/// Here a real snapshot is added and its checkout exchanged for a link to
/// itself, so its registration still names the path and resolving the path
/// fails with `ELOOP` where Windows answers `ERROR_ACCESS_DENIED`: the same
/// call, `canonical_prefix(record.path())`, failing the same way, with another
/// error. Unix, where such a link needs no privilege. Returns the sibling's
/// checkout path.
#[cfg(unix)]
fn plant_a_sibling_whose_checkout_cannot_be_read(fixture: &Fixture, key: u32) -> PathBuf {
    let path = a_sibling_snapshot(fixture, key);
    fs::remove_dir_all(&path).expect("take the sibling's checkout away");
    leave_a_link_to_itself(&path);
    // The plant must bite: the registry still names the sibling, and its path
    // fails to resolve with something other than absence.
    let name = path.file_name().expect("a checkout name").to_owned();
    assert!(
        fixture
            .manager
            .worktree_records()
            .expect("the registry lists")
            .iter()
            .any(|record| record.path().ends_with(&name)),
        "prerequisite not met: the registry no longer names the sibling"
    );
    assert!(
        matches!(
            canonical_prefix(&path),
            Err(UpstrokeError::Io { ref source, .. })
                if source.kind() != std::io::ErrorKind::NotFound
        ),
        "prerequisite not met: the sibling's path resolves, so nothing here fails to read it"
    );
    path
}

/// A link at `path` naming `path` itself: resolving it fails with `ELOOP`.
#[cfg(unix)]
fn leave_a_link_to_itself(path: &Path) {
    std::os::unix::fs::symlink(path, path).expect("leave a link to itself");
}

/// R7's observer: every wait of a registry access the call makes ends the
/// sibling's removal the witness left in flight, as the last handle on a
/// Windows checkout whose deletion is pending closing ends it — the link
/// standing in for that checkout is removed, and the path is absent from then
/// on — and is counted. With `plant_at`, the link is planted at that site's
/// `Before` hook rather than before the call.
#[cfg(unix)]
struct EndsTheSiblingsRemovalAtAPause {
    link: PathBuf,
    plant_at: Option<EffectSiteId>,
    pauses: usize,
}

#[cfg(unix)]
impl EffectHooks for EndsTheSiblingsRemovalAtAPause {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        if phase == HookPhase::Before && self.plant_at == Some(site) {
            fs::remove_dir_all(&self.link).expect("take the sibling's checkout away");
            leave_a_link_to_itself(&self.link);
        }
        Injection::Proceed
    }

    fn refusal_cause(&self) -> Option<String> {
        None
    }

    fn registry_pause(&mut self, _pause: std::time::Duration) -> Result<(), UpstrokeError> {
        self.pauses += 1;
        match fs::remove_file(&self.link) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => panic!(
                "end the sibling's removal at {}: {error}",
                self.link.display()
            ),
        }
    }
}

/// R7, what the resolution reads and refuses: a sibling whose checkout is a
/// link to nothing is not a path that failed to read. Resolving it reads the
/// link, and the refusal it makes is the gate's answer at once, as it was
/// before the resolution joined the registry access: no attempt is made again
/// and no deadline is waited out, so the refusal is never retyped as the
/// registry's.
#[cfg(unix)]
#[test]
fn a_sibling_whose_checkout_is_a_link_to_nothing_refuses_the_add_at_once() {
    let fixture = Fixture::created("r7-sibling-link-refused");
    let sibling = a_sibling_snapshot(&fixture, 1);
    fs::remove_dir_all(&sibling).expect("take the sibling's checkout away");
    std::os::unix::fs::symlink(fixture.root.join("nothing-here"), &sibling)
        .expect("leave a link to nothing in its place");
    let attempted_again = contended_attempts(fixture.manager.common_git_dir());

    let error = fixture
        .manager
        .add_snapshot(
            &mut NoHooks,
            &SnapshotName::gates(3, 0, 1),
            &SnapshotInput::Commit(oid(&fixture.head)),
        )
        .expect_err("a link on a listed path refuses the add");

    assert!(
        matches!(&error, UpstrokeError::Refused { message }
            if message.contains("is a symlink or reparse point")),
        "the refusal is the link's, as the resolution made it: {error:?}"
    );
    assert_eq!(
        contended_attempts(fixture.manager.common_git_dir()),
        attempted_again,
        "and the registry access never answered that it would attempt again"
    );
}

// Subprocesses select these Git environment tests by their exact libtest
// paths. Keep the entry points and their activation checks in this module.

/// Spawned by
/// [`snapshots_and_diffs::a_snapshot_ignores_a_replacement_object_and_materialises_the_judged_tree`].
#[test]
#[ignore = "subprocess helper"]
fn snapshot_replacement_helper() {
    if std::env::var_os(REPLACEMENT_WITNESS).is_none() {
        return;
    }
    assert_replacement_controls_pinned("snapshot");

    let fixture = Fixture::created("replace-objects");
    let file = fixture.base.join("replaced.txt");

    fs::write(&file, "A\n").expect("the judged content");
    git(&fixture.base, &["add", "replaced.txt"]);
    git(&fixture.base, &["commit", "-q", "-m", "the judged tree"]);
    let judged_commit = git(&fixture.base, &["rev-parse", "HEAD"]);
    let judged_tree = git(&fixture.base, &["rev-parse", "HEAD^{tree}"]);

    fs::write(&file, "B\n").expect("the other content");
    git(&fixture.base, &["add", "replaced.txt"]);
    git(&fixture.base, &["commit", "-q", "-m", "the other tree"]);
    let other_commit = git(&fixture.base, &["rev-parse", "HEAD"]);
    let other_tree = git(&fixture.base, &["rev-parse", "HEAD^{tree}"]);
    assert_ne!(judged_tree, other_tree, "two distinct trees");

    // Back to the judged commit, and the replacement in place.
    git(
        &fixture.base,
        &["checkout", "--detach", "--quiet", &judged_commit],
    );
    git(&fixture.base, &["replace", &judged_tree, &other_tree]);
    assert_eq!(
        git(&fixture.base, &["replace", "-l"]),
        judged_tree,
        "the replacement is in place"
    );
    assert_eq!(
        git(
            &fixture.base,
            &["rev-parse", "--verify", &format!("{judged_tree}^{{tree}}")]
        ),
        judged_tree,
        "and `rev-parse` still prints the judged tree, which is why the funnel's \
         resolve-once check cannot see the replacement"
    );

    replacement_and_probes::assert_snapshot_uses_judged_tree(&fixture, &judged_tree, &other_commit);
}

/// Spawned by
/// [`snapshots_and_diffs::a_role_process_in_a_snapshot_reads_the_judged_tree_not_a_replacement`].
#[test]
#[ignore = "subprocess helper"]
fn role_process_replacement_helper() {
    if std::env::var_os(REPLACEMENT_WITNESS).is_none() {
        return;
    }
    assert_replacement_controls_pinned("role-process");
    assert_a_role_process_sees_replacements("role-process");

    let fixture = Fixture::created("replace-role-process");
    let file = fixture.base.join("replaced.txt");

    fs::write(&file, "A\n").expect("the judged content");
    git(&fixture.base, &["add", "replaced.txt"]);
    git(&fixture.base, &["commit", "-q", "-m", "the judged tree"]);
    let judged_commit = git(&fixture.base, &["rev-parse", "HEAD"]);
    let judged_tree = git(&fixture.base, &["rev-parse", "HEAD^{tree}"]);

    fs::write(&file, "B\n").expect("the other content");
    git(&fixture.base, &["add", "replaced.txt"]);
    git(&fixture.base, &["commit", "-q", "-m", "the other tree"]);
    let other_commit = git(&fixture.base, &["rev-parse", "HEAD"]);
    let other_tree = git(&fixture.base, &["rev-parse", "HEAD^{tree}"]);
    assert_ne!(judged_tree, other_tree, "two distinct trees");

    git(
        &fixture.base,
        &["checkout", "--detach", "--quiet", &judged_commit],
    );
    git(&fixture.base, &["replace", &judged_tree, &other_tree]);
    // `git replace -l` lists under `GIT_REPLACE_REF_BASE`, so it would answer
    // `yes` about a namespace nothing reads; name `refs/replace/` itself.
    assert_eq!(
        git(
            &fixture.base,
            &["for-each-ref", "--format=%(refname)", "refs/replace/"]
        ),
        format!("refs/replace/{judged_tree}"),
        "the replacement is in place, under the namespace a reader looks in"
    );

    replacement_and_probes::assert_role_reads_judged_tree(&fixture, &judged_tree, &other_commit);
}

/// Run [`replacement_control_probe_helper`] as one leg of `row`, and return its
/// exit status.
fn run_replacement_control_probe(row: &HostileEnvironment, leg: Leg) -> std::process::ExitStatus {
    let mut command = Command::new(std::env::current_exe().expect("this test binary"));
    command
        .args([
            "--exact",
            "workspace_manager::tests::replacement_control_probe_helper",
            "--ignored",
            "--nocapture",
        ])
        .env(
            REPLACEMENT_CONTROL_PROBE,
            if leg == Leg::Neutralised {
                "pinned"
            } else {
                "live"
            },
        )
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if leg == Leg::Neutralised {
        // The operator's environment first, the neutralisation second: the
        // neutralisation is what this leg asserts wins.
        for (key, value) in row.controlled.iter().chain(&row.treatment) {
            command.env(key, value);
        }
        without_ambient_replacement_controls(&mut command);
    } else {
        // The controlled base first -- which is where this leg's baseline comes
        // from -- then the pins this row would otherwise be masked by, then the
        // row's own values.
        without_ambient_replacement_controls(&mut command);
        for key in row.lifted {
            command.env_remove(key);
        }
        for (key, value) in &row.controlled {
            command.env(key, value);
        }
        if leg == Leg::Treated {
            for (key, value) in &row.treatment {
                command.env(key, value);
            }
        }
    }
    command.status().expect("spawn the control probe")
}

/// Run [`replacement_control_probe_helper`] in its `pinned` mode with `env`
/// set, and return its exit status and both of its streams.
///
/// The neutralisation comes first, before anything `env` sets: it takes away
/// every control the machine running the suite exports -- a real credential
/// among them, on a box whose build wrapper exports one -- so the only controls
/// that can reach the child's output are the ones `env` put there.
fn refused_control_probe(env: &[(&str, &str)]) -> Output {
    let mut command = Command::new(std::env::current_exe().expect("this test binary"));
    without_ambient_replacement_controls(&mut command);
    command
        .args([
            "--exact",
            "workspace_manager::tests::replacement_control_probe_helper",
            "--ignored",
            "--nocapture",
        ])
        .env(REPLACEMENT_CONTROL_PROBE, "pinned");
    for &(key, value) in env {
        command.env(key, value);
    }
    command.output().expect("spawn the control probe")
}

/// `GIT_CONFIG` captures a fixture's own configuration write, and the
/// neutralisation takes it away before the write happens (PR #271, round 3).
///
/// It is the one enumerated name that is not a control over what a Git child
/// *reads* -- measured, a probe under it still honours `refs/replace/*`, and
/// git-config(1) says the variable has no effect on commands other than `git
/// config`. What it does is redirect that command's **write**, so
/// [`pin_replacement_refs_in`]'s pin would succeed, land in the operator's
/// file, and leave the repository saying nothing about the question the fixture
/// thought it had answered. That is why it is removed rather than tolerated,
/// and this is the measurement rather than the argument.
#[test]
fn a_redirected_git_config_cannot_capture_a_fixtures_own_pin() {
    let tree = scratch("git-config-redirect");
    let root = tree.path();
    let repo = root.join("repo");
    create_dir(&repo);
    // Neutralised, because `GIT_TEMPLATE_DIR` writes into a repository at
    // creation and this one's local file is the whole measurement below.
    let mut init = Command::new("git");
    init.arg("-C").arg(&repo).args(["init", "-q", "-b", "main"]);
    without_ambient_replacement_controls(&mut init);
    assert!(
        init.status().expect("run git").success(),
        "the repository this test measures in was never created"
    );
    let elsewhere = root.join("elsewhere.cfg");
    write_file(&elsewhere, b"");

    let pin = |neutralised: bool| {
        let mut command = Command::new("git");
        command
            .arg("-C")
            .arg(&repo)
            .args(["config", "core.useReplaceRefs", "true"])
            .env("GIT_CONFIG", &elsewhere);
        if neutralised {
            without_ambient_replacement_controls(&mut command);
        }
        assert!(
            command.status().expect("run git").success(),
            "the pin itself failed, so neither leg below measures where it landed"
        );
        // **The read-back is neutralised too, and its exit status is asserted**
        // (PR #271, round 4). It was not, and that was the same read-back bug
        // this pull request had already fixed in `gates.rs`: with an ambient
        // `GIT_CONFIG` pointing anywhere, `git config --local --get` exits
        // `129` on `only one config file at a time`, prints nothing, and an
        // observer that reads empty stdout as "the key is absent" reports a pin
        // that succeeded as a pin that never landed. Measured: this test exited
        // `101` under `GIT_CONFIG` at an empty file and `0` with it unset. A
        // silent observer is not a weaker observer, it is a wrong one, and the
        // rule is every observer's rather than the one a reviewer named.
        let mut read_back = Command::new("git");
        read_back
            .arg("-C")
            .arg(&repo)
            .args(["config", "--local", "--get", "core.useReplaceRefs"]);
        without_ambient_replacement_controls(&mut read_back);
        let read = read_back.output().expect("run git");
        // `--get` exits `1` when the key is absent, which is an answer about
        // the repository; anything else means the read never happened.
        assert!(
            matches!(read.status.code(), Some(0 | 1)),
            "the read-back did not answer about the repository: {:?}, {}",
            read.status.code(),
            String::from_utf8_lossy(&read.stderr)
        );
        (
            String::from_utf8_lossy(&read.stdout).trim().to_owned(),
            fs::read_to_string(&elsewhere).expect("the redirected file"),
        )
    };

    let (local, redirected) = pin(false);
    assert_eq!(
        local, "",
        "the repository's own config answered, so `GIT_CONFIG` did not capture \
         the write and this test measures nothing"
    );
    assert!(
        redirected.contains("useReplaceRefs"),
        "`GIT_CONFIG` did not take the write either: {redirected}"
    );

    write_file(&elsewhere, b"");
    let (local, redirected) = pin(true);
    assert_eq!(
        local, "true",
        "the pin did not reach the repository it names with `GIT_CONFIG` removed"
    );
    assert_eq!(
        redirected, "",
        "the pin still reached the operator's file: {redirected}"
    );
}

/// Spawned by
/// [`replacement_and_probes::the_neutraliser_defeats_every_ambient_control_it_enumerates`].
///
/// The `live` arm exits [`REPLACEMENT_DISABLED_EXIT`] rather than panicking,
/// because *observing* that a treatment disabled replacements is the answer
/// that leg exists to collect, and a panic would spell it `101` -- the same
/// code a `git` that never ran gives. Keeping the two apart is half of the
/// round-4 repair to this grid: a backslash in `TMPDIR` used to make the raw
/// leg fail at `git config`'s parser, and the grid credited that as evidence
/// that the row suppressed replacement.
#[test]
#[ignore = "subprocess helper"]
fn replacement_control_probe_helper() {
    match std::env::var_os(REPLACEMENT_CONTROL_PROBE) {
        None => (),
        Some(mode) if mode == *"pinned" => assert_replacement_controls_pinned("control-probe"),
        Some(_) => {
            // Bound rather than tested inline so the verdict is one value: a
            // `RefsElsewhere` and a `NotHonoured` are the same answer to the
            // grid and a different answer to a reader.
            let verdict = replacement_liveness("control-probe");
            if verdict != ReplacementLiveness::Live {
                std::process::exit(REPLACEMENT_DISABLED_EXIT);
            }
        }
    }
}

/// Spawned by [`snapshots_and_diffs::quiescence_holds_when_the_recorded_tree_carries_a_replacement`].
///
/// [`assert_replacement_controls_pinned`] is the round-3 repair, and it is the
/// first statement for a reason: it refuses the enumerated controls by name and
/// then measures, over a throwaway repository in *this* environment, that
/// `refs/replace/*` is honoured at all. The witness below is worth nothing
/// unless it is, and a mechanism nobody enumerated fails there rather than
/// passing here.
#[test]
#[ignore = "subprocess helper"]
fn quiescence_replacement_helper() {
    if std::env::var_os(REPLACEMENT_WITNESS).is_none() {
        return;
    }
    assert_replacement_controls_pinned("quiescence");

    let fixture = Fixture::created("replace-quiescence");
    replacement_and_probes::assert_quiescence_over_replaced_tree(&fixture);
}

// -----------------------------------------------------------------------
// Worktree.Verify and forced removal
// -----------------------------------------------------------------------

/// `Worktree.Verify` writes **nothing** — no object, and not the index
/// (`PR5-CONF-002`).
///
/// `identity` says "Worktree.Verify is a read-only quiescence observation
/// (no effect)" and `WorktreeSite::Verify::is_read_only()` is frozen at
/// `true`. The implementation ran `git write-tree`, whose own comment
/// claimed it "creates no object that is not already implied by the index it
/// reads" — and measured against git 2.43.0, an index carrying staged
/// content whose tree object was never written gains **two loose objects**,
/// with the index rewritten 104 → 165 bytes as the `TREE` cache-tree
/// extension is added. A second `git write-tree` inserted into `quiescence`
/// survived the whole suite, because nothing observed the object store or
/// the index around Verify.
///
/// The two axes this crosses are the *verdict* and the *state of the object
/// store*. Every other Verify test holds the store constant — it calls
/// `write-tree` in the fixture first, which leaves a valid cache-tree and
/// every tree already present, the one state in which `write-tree` writes
/// nothing. What varies here is the state: the reachable prefix
/// `Object.CandidateStage` leaves *before* `Object.CandidateWriteTree` runs.
/// Both verdicts are driven in it, so a repair that were read-only only on
/// the failing path would fail here.
#[test]
fn verify_writes_no_object_and_does_not_rewrite_the_index() {
    let fixture = Fixture::created("verify-readonly");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let path = fixture.manager.slot_path(&slot);
    let common = PathBuf::from(git(
        &path,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    ));
    let index = git_dir_of(&path)
        .expect("git dir")
        .expect("a linked worktree")
        .join("index");

    // ---- The mismatch verdict, in the state where write-tree writes ----
    //
    // The reachable prefix: content staged into the index, and no tree
    // object written for it. `git add` writes the blob and invalidates the
    // cache-tree; the trees are what `Object.CandidateWriteTree` would add.
    // The recorded tree is an *older* one that really is in the store —
    // which is the production shape, since it was written by an earlier
    // `Object.CandidateWriteTree`.
    fs::write(path.join("staged.txt"), "staged\n").expect("stage a file");
    fs::create_dir_all(path.join("nested")).expect("a subdirectory");
    fs::write(path.join("nested/deep.txt"), "deep\n").expect("stage a nested file");
    git(&path, &["add", "-A"]);
    let recorded = git(&path, &["rev-parse", "HEAD^{tree}"]);

    let before_objects = loose_objects(&common);
    let before_index = fs::read(&index).expect("the index");
    let mismatch = fixture
        .manager
        .verify_worktree(
            &mut NoHooks,
            &slot,
            &Quiescence::HoldsTree(recorded.clone()),
        )
        .expect("verify");
    assert!(
        matches!(mismatch, Err(VerifyFailure::TreeMismatch { .. })),
        "staged content the recorded tree does not carry is a mismatch: {mismatch:?}"
    );
    assert_eq!(
        loose_objects(&common),
        before_objects,
        "Worktree.Verify created an object; `identity` calls it a read-only \
             observation with no effect"
    );
    assert_eq!(
        fs::read(&index).expect("the index"),
        before_index,
        "Worktree.Verify rewrote {} ({} bytes before); a read-only observation \
             does not update the index's cache-tree",
        index.display(),
        before_index.len()
    );

    // The premise, proved rather than asserted: this really is a state in
    // which `write-tree` writes. Run it, and watch the store grow. Without
    // this the two assertions above would pass just as well against the one
    // state — valid cache-tree, every tree present — in which the pre-repair
    // code was already read-only by accident.
    let held = git(&path, &["write-tree"]);
    let after_control = loose_objects(&common);
    assert!(
        after_control.len() > before_objects.len(),
        "the control: `git write-tree` here must create objects, or this test \
             measures nothing ({} then, {} now)",
        before_objects.len(),
        after_control.len()
    );
    assert!(
        after_control.contains(&held),
        "and one of them is the tree the index holds"
    );

    // ---- The holds-it verdict, in the state where write-tree rewrites ----
    //
    // A different discriminator, because a different half of the effect is
    // available: the trees now all exist, so `write-tree` would create no
    // object — but the cache-tree can be invalidated without changing what
    // the index *holds*, and then `write-tree` rewrites `.git/index` to put
    // it back. Measured on git 2.43.0: same tree id, 0 new objects, index
    // bytes changed.
    fs::write(path.join("staged.txt"), "other\n").expect("change the file");
    git(&path, &["add", "staged.txt"]);
    fs::write(path.join("staged.txt"), "staged\n").expect("change it back");
    git(&path, &["add", "staged.txt"]);

    let before_objects = loose_objects(&common);
    let before_index = fs::read(&index).expect("the index");
    let held_verdict = fixture
        .manager
        .verify_worktree(&mut NoHooks, &slot, &Quiescence::HoldsTree(held.clone()))
        .expect("verify");
    assert_eq!(
        held_verdict,
        Ok(()),
        "the worktree does hold {held}, and Verify must still say so"
    );
    assert_eq!(
        loose_objects(&common),
        before_objects,
        "Worktree.Verify created an object on the quiescent path"
    );
    assert_eq!(
        fs::read(&index).expect("the index"),
        before_index,
        "Worktree.Verify rewrote {} on the quiescent path: a read-only \
             observation does not restore the index's cache-tree",
        index.display()
    );

    // The second control: `write-tree` in this state writes no object and
    // rewrites the index anyway, so the assertion that bit is the index one.
    assert_eq!(
        git(&path, &["write-tree"]),
        held,
        "the index still holds the same tree"
    );
    assert_eq!(
        loose_objects(&common),
        before_objects,
        "the control: no object was available to create here"
    );
    assert_ne!(
        fs::read(&index).expect("the index"),
        before_index,
        "the control: `git write-tree` here must rewrite the index, or the \
             assertion above measures nothing"
    );
}

#[test]
fn worktree_verify_answers_every_non_quiescence_by_name() {
    let fixture = Fixture::created("verify");
    let slot = fixture.task("alpha", 1);
    let path = fixture.manager.slot_path(&slot);
    let at_head = Quiescence::AtBase(fixture.head.clone());

    assert_eq!(
        fixture.manager.quiescence(&path, &at_head).expect("verify"),
        Err(VerifyFailure::NotRegistered)
    );

    fixture.add_task(&mut NoHooks, "alpha", 1);
    assert_eq!(
        fixture.manager.quiescence(&path, &at_head).expect("verify"),
        Ok(()),
        "a fresh detached worktree at the recorded base is quiescent"
    );

    // HEAD elsewhere.
    assert!(matches!(
        fixture
            .manager
            .quiescence(&path, &Quiescence::AtBase(fixture.seed.clone()))
            .expect("verify"),
        Err(VerifyFailure::HeadMismatch { .. })
    ));

    // The retained cumulative tree.
    let tree = git(&path, &["write-tree"]);
    assert_eq!(
        fixture
            .manager
            .quiescence(&path, &Quiescence::HoldsTree(tree))
            .expect("verify"),
        Ok(())
    );
    assert!(matches!(
        fixture
            .manager
            .quiescence(&path, &Quiescence::HoldsTree("0".repeat(40)))
            .expect("verify"),
        Err(VerifyFailure::TreeMismatch { .. })
    ));

    // Every administrative residue element, one at a time.
    let git_dir = git_dir_of(&path)
        .expect("git dir")
        .expect("linked worktree");
    for (name, element) in [
        ("index.lock", ResidueElement::IndexLock),
        ("CHERRY_PICK_HEAD", ResidueElement::CherryPickHead),
        ("MERGE_HEAD", ResidueElement::MergeHead),
        ("MERGE_MSG", ResidueElement::MergeMsg),
        // The held form of each state file: a writer killed between creating
        // its lock and renaming it into place. It is the same command's state,
        // and the form that makes the next writer of that name fail outright.
        ("CHERRY_PICK_HEAD.lock", ResidueElement::CherryPickHead),
        ("MERGE_HEAD.lock", ResidueElement::MergeHead),
        ("MERGE_MSG.lock", ResidueElement::MergeMsg),
        ("REVERT_HEAD", ResidueElement::SequencerState),
        ("REVERT_HEAD.lock", ResidueElement::SequencerState),
    ] {
        fs::write(git_dir.join(name), "x\n").expect("plant residue");
        assert_eq!(
            fixture.manager.quiescence(&path, &at_head).expect("verify"),
            Err(VerifyFailure::Residue(element)),
            "{name} must make the worktree non-quiescent"
        );
        fs::remove_file(git_dir.join(name)).expect("clear residue");
    }
    fs::create_dir_all(git_dir.join("sequencer")).expect("plant sequencer state");
    assert_eq!(
        fixture.manager.quiescence(&path, &at_head).expect("verify"),
        Err(VerifyFailure::Residue(ResidueElement::SequencerState))
    );
    fs::remove_dir_all(git_dir.join("sequencer")).expect("clear");

    // A missing checkout.
    fs::remove_dir_all(&path).expect("remove the checkout");
    assert_eq!(
        fixture.manager.quiescence(&path, &at_head).expect("verify"),
        Err(VerifyFailure::Missing)
    );
}

#[test]
fn forced_removal_clears_every_administrative_residue_and_is_idempotent() {
    let fixture = Fixture::created("forced-removal");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let path = fixture.manager.slot_path(&slot);
    let git_dir = git_dir_of(&path)
        .expect("git dir")
        .expect("linked worktree");
    // The element list is `ResidueElement::ALL` — PR3's, frozen — not an
    // array written here. The hand-written array this replaced named six
    // of the seven filesystem elements and omitted the `locked` marker of
    // a registered-but-unpopulated worktree, so the test's own name
    // ("every administrative residue") overclaimed: `git worktree prune`
    // *skips* a locked entry, which is why `remove_worktree` clears it, and
    // deleting that clearing left this test green. Measured as a surviving
    // mutation against this test alone.
    let mut planted = 0;
    for element in ResidueElement::ALL {
        match element {
            ResidueElement::IndexLock => {
                fs::write(git_dir.join("index.lock"), "x\n").expect("plant");
            }
            ResidueElement::CherryPickHead => {
                fs::write(git_dir.join("CHERRY_PICK_HEAD"), "x\n").expect("plant");
            }
            ResidueElement::MergeHead => {
                fs::write(git_dir.join("MERGE_HEAD"), "x\n").expect("plant");
            }
            ResidueElement::MergeMsg => {
                fs::write(git_dir.join("MERGE_MSG"), "x\n").expect("plant");
            }
            ResidueElement::OrigHead => {
                fs::write(git_dir.join("ORIG_HEAD"), "x\n").expect("plant");
            }
            ResidueElement::SequencerState => {
                fs::create_dir_all(git_dir.join("sequencer")).expect("plant");
            }
            ResidueElement::RegisteredUnpopulatedWorktree => {
                // Git holds this for the whole of an interrupted `add`, and
                // it is the one element that *blocks* the reclaim path.
                fs::write(git_dir.join("locked"), "initializing\n").expect("plant");
            }
            // Not administrative residue in a git dir: objects are R27 and
            // leave with Git, never with the worktree.
            ResidueElement::UnreferencedObject | ResidueElement::TemporaryObjectFile => {
                continue;
            }
        }
        planted += 1;
    }
    assert_eq!(
        planted,
        ResidueElement::ALL.len() - 2,
        "every element of the frozen enum except the two object classes is planted"
    );
    assert_eq!(planted, 7, "seven administrative elements");

    fixture
        .manager
        .remove_worktree(&mut NoHooks, &slot)
        .expect("forced removal succeeds over administrative residue");
    assert!(!path.exists());
    assert!(!git_dir.exists(), "the residue left with the worktree");
    assert!(
        !fixture
            .manager
            .worktree_records()
            .expect("records")
            .iter()
            .any(|record| record.path().ends_with("kalpha-g1"))
    );

    fixture
        .manager
        .remove_worktree(&mut NoHooks, &slot)
        .expect("and is idempotent");
}

// -----------------------------------------------------------------------
// Byte-safe changed paths
// -----------------------------------------------------------------------

/// A clean worktree of a **different repository** at the recorded path
/// fails verification (`PR5-WORKSPACE-019`).
///
/// `generation`: "`Worktree.Verify`: the recorded path is a linked worktree
/// of **this** repository". `worktree_verify_answers_every_non_quiescence_
/// by_name` drives every other failure by name and never this one — no
/// fixture built a second repository — so the identity half of the sentence
/// was unobserved and deleting the common-git-dir comparison changed
/// nothing. The foreign worktree holds the **same commit object**, so a
/// verifier that only compared HEAD would still pass it.
#[test]
fn a_worktree_of_another_repository_at_the_recorded_path_is_not_this_ones() {
    let fixture = Fixture::created("foreign-repo");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let path = fixture.manager.slot_path(&slot);

    // A second repository holding the very same commit object, so identity
    // is the only thing that separates its checkout from the real one.
    let foreign = fixture.root.join("foreign");
    fs::create_dir_all(&foreign).expect("foreign repo");
    git(&foreign, &["init", "-q", "-b", "main"]);
    git(&foreign, &["config", "user.email", "tests@upstroke.local"]);
    git(&foreign, &["config", "user.name", "upstroke tests"]);
    git(
        &foreign,
        &["fetch", "-q", &fixture.base.to_string_lossy(), "main"],
    );
    let fetched = git(&foreign, &["rev-parse", "FETCH_HEAD"]);
    assert_eq!(
        fetched, fixture.head,
        "the foreign repository holds the identical commit object"
    );

    // The recorded path stays registered in **this** repository — a
    // verifier that stopped at "is it registered here" must still be
    // reached — while the checkout sitting there belongs to the other one.
    let theirs = fixture.root.join("theirs");
    git(
        &foreign,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            &theirs.to_string_lossy(),
            &fetched,
        ],
    );
    let foreign_gitfile = fs::read(theirs.join(".git")).expect("their .git file");
    fs::write(path.join(".git"), &foreign_gitfile).expect("point the checkout at their repo");

    assert!(
        fixture
            .manager
            .quiescence(&path, &Quiescence::AtBase(fixture.head.clone()))
            .expect("verify")
            != Err(VerifyFailure::NotRegistered),
        "the path is still registered here, so this is not the registration check"
    );
    assert_eq!(
        git(&path, &["rev-parse", "HEAD"]),
        fixture.head,
        "and a HEAD-only verifier would see exactly what it expects"
    );
    assert_eq!(
        fixture
            .manager
            .quiescence(&path, &Quiescence::AtBase(fixture.head.clone()))
            .expect("verify"),
        Err(VerifyFailure::ForeignRepository),
        "but it is another repository's worktree at this repository's recorded path"
    );
}

/// The root-level name the resolution manifest reserves, in every state a
/// task worktree can hold it in, and what the two readers of that state do.
///
/// `resolution_manifest` is the read a conflict repair makes, and
/// `candidate_stage` decides from the same reading whether to exclude the
/// name from its `add -A`, whether to stage what the index held under it
/// first, and whether to consume it afterwards; the index and the disk
/// afterwards say what it decided. The attempt-level tests drive each state
/// through a capture; this one pins the classification itself, the symbolic
/// link, the tracked and the untracked case variants, and the ignored
/// manifest standing where a tracked directory was included — and that the
/// worker's manifest, by whichever spelling the checkout lists it, never
/// outlives a staging.
#[test]
fn the_manifests_name_is_read_by_what_holds_it_and_excluded_only_when_it_is_the_workers() {
    let fixture = Fixture::created("manifest-name");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let path = fixture.manager.slot_path(&slot);
    let manifest = path.join(RESOLUTION_MANIFEST);
    let staged = || {
        git(
            &path,
            &[
                "ls-files",
                "--",
                &format!(":(top,literal,icase){RESOLUTION_MANIFEST}"),
            ],
        )
        .lines()
        .map(str::to_owned)
        .collect::<Vec<_>>()
    };
    let stage = || {
        fixture
            .manager
            .candidate_stage(&mut NoHooks, &slot, &[])
            .expect("stage")
    };
    let declared = |path: &str| {
        ResolutionManifest::Declared(vec![Declaration {
            path: path.to_owned(),
            kind: ResolutionKind::Resolved,
        }])
    };

    // Absent.
    assert_eq!(
        fixture.manager.resolution_manifest(&slot).expect("read"),
        ResolutionManifest::Absent
    );
    stage();
    assert!(staged().is_empty());

    // The worker's manifest: read; kept out of the index by the exclusion;
    // and removed by the staging, which does not know — and does not ask —
    // whether the capture read it. Twice, because the second write is the
    // shape PR #249's fifth-round reviews found kept: a manifest a capture
    // had no use for, standing until a later capture had.
    for _ in 0..2 {
        fs::write(&manifest, "resolved c.txt\n").expect("write");
        assert_eq!(
            fixture.manager.manifest_name(&path).expect("classify"),
            ManifestName::Manifest {
                spelling: RESOLUTION_MANIFEST.to_owned(),
                ignored: false,
                displaces_directory: false,
            }
        );
        assert_eq!(
            fixture.manager.resolution_manifest(&slot).expect("read"),
            declared("c.txt")
        );
        stage();
        assert!(
            staged().is_empty(),
            "an untracked manifest is excluded from the `add -A`"
        );
        assert!(
            !manifest.exists(),
            "and no staging leaves the worker's manifest behind: a declaration is applied once, \
             by the capture of the attempt that wrote it, and a manifest nothing governed is \
             removed unread"
        );
    }

    // The same, ignored: read all the same, kept out by the ignore rules, and
    // removed the same way (`clean -x`).
    fs::write(&manifest, "resolved c.txt\n").expect("write");
    fs::write(path.join(".gitignore"), format!("{RESOLUTION_MANIFEST}\n")).expect("ignore");
    assert_eq!(
        fixture.manager.manifest_name(&path).expect("classify"),
        ManifestName::Manifest {
            spelling: RESOLUTION_MANIFEST.to_owned(),
            ignored: true,
            displaces_directory: false,
        }
    );
    assert!(matches!(
        fixture.manager.resolution_manifest(&slot).expect("read"),
        ResolutionManifest::Declared(_)
    ));
    stage();
    assert!(staged().is_empty());
    assert_eq!(
        git(&path, &["ls-files", "--", ".gitignore"]),
        ".gitignore",
        "the `add -A` ran: the ignore file itself is staged"
    );
    assert!(!manifest.exists(), "`clean -x` reaches an ignored manifest");
    fs::remove_file(path.join(".gitignore")).expect("unignore");
    git(&path, &["rm", "--quiet", "--cached", "--", ".gitignore"]);

    // A symbolic link: not a regular file, so not the worker's manifest;
    // refused by the read, staged as the link it is by the `add -A`, and
    // left where it is — the removal is of the worker's manifest only.
    #[cfg(unix)]
    {
        fs::write(path.join("elsewhere.txt"), "resolved c.txt\n").expect("target");
        std::os::unix::fs::symlink("elsewhere.txt", &manifest).expect("link");
        let refused = fixture
            .manager
            .resolution_manifest(&slot)
            .expect_err("a link is not the manifest");
        assert!(
            matches!(&refused, UpstrokeError::Refused { message }
                if message.contains("is a symbolic link")),
            "{refused}"
        );
        stage();
        assert_eq!(staged(), vec![RESOLUTION_MANIFEST.to_owned()]);
        assert!(manifest.symlink_metadata().is_ok(), "the link stays");
        git(
            &path,
            &["rm", "--quiet", "--cached", "--", RESOLUTION_MANIFEST],
        );
        fs::remove_file(&manifest).expect("unlink");
        fs::remove_file(path.join("elsewhere.txt")).expect("target removed");
        git(&path, &["rm", "--quiet", "--cached", "--", "elsewhere.txt"]);
    }

    // A directory: the same refusal, its contents ordinary paths, and the
    // directory left where it is.
    fs::create_dir(&manifest).expect("directory");
    fs::write(manifest.join("data.txt"), "data\n").expect("data");
    let refused = fixture
        .manager
        .resolution_manifest(&slot)
        .expect_err("a directory is not the manifest");
    assert!(
        matches!(&refused, UpstrokeError::Refused { message } if message.contains("is a directory")),
        "{refused}"
    );
    stage();
    assert_eq!(
        staged(),
        vec![format!("{RESOLUTION_MANIFEST}/data.txt")],
        "a directory of the name holds ordinary paths, and they are staged"
    );
    assert!(manifest.is_dir());

    // A regular file standing where that directory was: the index still holds
    // the directory's file, the working tree holds the worker's manifest. The
    // read is the worker's; the staging stages the directory's deletion —
    // which the exclusion, a directory prefix too, would have kept out — and
    // the worker's file stays out and goes.
    fs::remove_dir_all(&manifest).expect("the worker removes the directory");
    fs::write(&manifest, "resolved c.txt\n").expect("and writes its manifest at the name");
    assert_eq!(
        fixture.manager.manifest_name(&path).expect("classify"),
        ManifestName::Manifest {
            spelling: RESOLUTION_MANIFEST.to_owned(),
            ignored: false,
            displaces_directory: true,
        }
    );
    assert!(
        matches!(
            fixture.manager.resolution_manifest(&slot).expect("read"),
            ResolutionManifest::Declared(_)
        ),
        "a regular file at the name is the worker's, whatever the index held under the name"
    );
    stage();
    assert!(
        staged().is_empty(),
        "the directory's file is gone from the index and the worker's file is not in it: {:?}",
        staged()
    );
    assert!(!manifest.exists());

    // The same transition with the manifest ignored (PR #249's fifth-round
    // regression review): the fourth round's `add -A` of what the index held
    // under the name collected the ignored file at the name as a path its
    // pathspec named, and exited 1 after staging the deletion, which aborted
    // the capture. `add -u` walks the index alone.
    fs::create_dir(&manifest).expect("the directory again");
    fs::write(manifest.join("data.txt"), "data\n").expect("data");
    git(
        &path,
        &["add", "--", &format!("{RESOLUTION_MANIFEST}/data.txt")],
    );
    fs::remove_dir_all(&manifest).expect("the worker removes the directory");
    fs::write(&manifest, "resolved c.txt\n").expect("and writes its manifest at the name");
    fs::write(path.join(".gitignore"), format!("{RESOLUTION_MANIFEST}\n")).expect("ignore");
    assert_eq!(
        fixture.manager.manifest_name(&path).expect("classify"),
        ManifestName::Manifest {
            spelling: RESOLUTION_MANIFEST.to_owned(),
            ignored: true,
            displaces_directory: true,
        }
    );
    fixture
        .manager
        .candidate_stage(&mut NoHooks, &slot, &[])
        .expect("an ignored manifest standing where a tracked directory was stages");
    assert!(
        staged().is_empty(),
        "the directory's deletion is staged and the ignored file is not: {:?}",
        staged()
    );
    assert_eq!(git(&path, &["ls-files", "--", ".gitignore"]), ".gitignore");
    assert!(!manifest.exists(), "and the ignored manifest is removed");
    fs::remove_file(path.join(".gitignore")).expect("unignore");
    git(&path, &["rm", "--quiet", "--cached", "--", ".gitignore"]);

    // Tracked, as spelt: the repository's file, whatever the working tree
    // holds there; refused by the read, its edit staged by the `add -A`, and
    // the file left where it is.
    fs::write(&manifest, "application data\n").expect("write");
    git(&path, &["add", "--", RESOLUTION_MANIFEST]);
    fs::write(&manifest, "resolved c.txt\n").expect("the worker overwrites it");
    assert_eq!(
        fixture.manager.manifest_name(&path).expect("classify"),
        ManifestName::Tracked {
            spelling: RESOLUTION_MANIFEST.to_owned(),
        }
    );
    let refused = fixture
        .manager
        .resolution_manifest(&slot)
        .expect_err("a tracked file is not the manifest");
    assert!(
        matches!(&refused, UpstrokeError::Refused { message }
            if message.contains("tracks `.upstroke-resolved`")),
        "{refused}"
    );
    stage();
    assert_eq!(
        git(&path, &["show", &format!(":{RESOLUTION_MANIFEST}")]),
        "resolved c.txt",
        "the edit to the repository's file is staged like any other"
    );
    assert!(manifest.is_file(), "the repository's file is not removed");
    git(
        &path,
        &["rm", "--quiet", "--cached", "--", RESOLUTION_MANIFEST],
    );
    fs::remove_file(&manifest).expect("remove");

    // Tracked in another case: the repository's on every platform, refused
    // naming the index's spelling. On a checkout that folds case the
    // lowercase name *is* that file (PR #249's fourth-round manifest-contract
    // review, natively on the Windows guest, where the exact-spelling reads
    // answered nothing and the repository's file was read as the manifest);
    // on one that does not, a file the worker writes there is a second file,
    // staged as one, because a name the index holds in any case is the
    // repository's and no exclusion is made for it.
    let upper = path.join(".UPSTROKE-RESOLVED");
    fs::write(&upper, "application data\n").expect("write");
    git(&path, &["add", "--", ".UPSTROKE-RESOLVED"]);
    let refused = fixture
        .manager
        .resolution_manifest(&slot)
        .expect_err("a tracked case variant is not the manifest");
    assert!(
        matches!(&refused, UpstrokeError::Refused { message }
            if message.contains("tracks `.UPSTROKE-RESOLVED`")
                && message.contains("by case alone")),
        "{refused}"
    );
    fs::write(&manifest, "resolved c.txt\n").expect("the worker writes the lowercase name");
    let refused = fixture
        .manager
        .resolution_manifest(&slot)
        .expect_err("still not the manifest");
    assert!(
        matches!(&refused, UpstrokeError::Refused { message }
            if message.contains("tracks `.UPSTROKE-RESOLVED`")),
        "{refused}"
    );
    stage();
    let folds_case = fs::read(&upper).expect("the tracked file") == b"resolved c.txt\n";
    assert_eq!(
        folds_case,
        cfg!(any(windows, target_os = "macos")),
        "whether the lowercase write landed in the tracked file is the checkout's answer, \
         recorded for the platform the suite runs on"
    );
    if folds_case {
        assert_eq!(
            git(&path, &["show", ":.UPSTROKE-RESOLVED"]),
            "resolved c.txt",
            "the worker's write was to the tracked file, staged like any other edit"
        );
        git(
            &path,
            &["rm", "--quiet", "--cached", "--", ".UPSTROKE-RESOLVED"],
        );
    } else {
        assert_eq!(
            staged(),
            vec![
                ".UPSTROKE-RESOLVED".to_owned(),
                RESOLUTION_MANIFEST.to_owned()
            ],
            "a second file, staged as one"
        );
        git(
            &path,
            &["rm", "--quiet", "--cached", "--", ".UPSTROKE-RESOLVED"],
        );
        git(
            &path,
            &["rm", "--quiet", "--cached", "--", RESOLUTION_MANIFEST],
        );
        fs::remove_file(&manifest).expect("remove the second file");
    }
    fs::remove_file(&upper).expect("remove the tracked variant");
    assert!(staged().is_empty() && !manifest.exists() && !upper.exists());

    // Untracked in another case (PR #249's fifth-round manifest-contract
    // review, natively on the Windows guest): the directory already holds an
    // untracked `.Upstroke-Resolved` when the worker writes its declaration
    // through the lowercase name. On a checkout that folds case the two names
    // are one file, listed by the directory's spelling, which the
    // exact-spelling reads at `6448262e` did not find: the worker's manifest
    // was classified ignored, staged into the candidate under that spelling
    // by the bare `add -A`, and left on disk. The spelling the checkout lists
    // is now the spelling the exclusion and the removal use; on a checkout
    // that does not fold case the variant is a second file, staged as one,
    // and the file spelt as written is the manifest.
    let variant = path.join(".Upstroke-Resolved");
    fs::write(&variant, "resolved c.txt\n").expect("the variant first");
    fs::write(&manifest, "resolved d.txt\n").expect("then the lowercase name");
    let folds_case = fs::read(&variant).expect("the variant") == b"resolved d.txt\n";
    assert_eq!(folds_case, cfg!(any(windows, target_os = "macos")));
    let spelling = if folds_case {
        ".Upstroke-Resolved"
    } else {
        RESOLUTION_MANIFEST
    };
    assert_eq!(
        fixture.manager.manifest_name(&path).expect("classify"),
        ManifestName::Manifest {
            spelling: spelling.to_owned(),
            ignored: false,
            displaces_directory: false,
        },
        "the worker's manifest is the file the checkout lists, by its spelling"
    );
    assert_eq!(
        fixture.manager.resolution_manifest(&slot).expect("read"),
        declared("d.txt"),
        "read by that spelling: the lowercase write's bytes"
    );
    stage();
    if folds_case {
        assert!(
            staged().is_empty(),
            "one file, excluded under the spelling the checkout lists: {:?}",
            staged()
        );
        assert!(
            !manifest.exists() && !variant.exists(),
            "and removed under that spelling"
        );
    } else {
        assert_eq!(
            staged(),
            vec![".Upstroke-Resolved".to_owned()],
            "the variant is a second file, staged as one; the manifest is excluded"
        );
        assert!(
            !manifest.exists() && variant.is_file(),
            "the manifest is removed and the second file is not"
        );
        git(
            &path,
            &["rm", "--quiet", "--cached", "--", ".Upstroke-Resolved"],
        );
        fs::remove_file(&variant).expect("remove the second file");
    }
    assert!(staged().is_empty());

    // The same variant, ignored: the ignore rules keep it out, no exclusion is
    // appended for it, and the removal reaches it under its spelling.
    fs::write(path.join(".gitignore"), format!("{RESOLUTION_MANIFEST}\n")).expect("ignore");
    fs::write(&variant, "resolved c.txt\n").expect("the variant first");
    fs::write(&manifest, "resolved d.txt\n").expect("then the lowercase name");
    // `check-ignore` exits 1 for a path the rules do not reach, so not the
    // panicking helper: whether `.upstroke-resolved` in `.gitignore` reaches
    // `.Upstroke-Resolved` is the checkout's answer (`core.ignorecase`).
    let ignored_variant = git_out(
        &path,
        &[
            "check-ignore",
            "--no-index",
            "-q",
            "--",
            ".Upstroke-Resolved",
        ],
    )
    .status
    .success();
    assert_eq!(
        fixture.manager.manifest_name(&path).expect("classify"),
        ManifestName::Manifest {
            spelling: spelling.to_owned(),
            ignored: if folds_case { ignored_variant } else { true },
            displaces_directory: false,
        },
        "whether the ignore rules reach the variant's spelling is the checkout's answer"
    );
    stage();
    assert!(
        staged().is_empty() || staged() == vec![".Upstroke-Resolved".to_owned()],
        "{:?}",
        staged()
    );
    assert!(
        !manifest.exists(),
        "removed under its spelling, `-x` reaching an ignored file"
    );
    if !folds_case {
        assert!(variant.is_file());
        if staged() == vec![".Upstroke-Resolved".to_owned()] {
            git(
                &path,
                &["rm", "--quiet", "--cached", "--", ".Upstroke-Resolved"],
            );
        }
        fs::remove_file(&variant).expect("remove the second file");
    }
    fs::remove_file(path.join(".gitignore")).expect("unignore");
    git(&path, &["rm", "--quiet", "--cached", "--", ".gitignore"]);
}

/// PR #249's fourth-round regression review, finding 2: the read of the
/// paths the index still holds passed every recorded path as one argument,
/// and a valid index of 13,000 resolved conflicts of 180 characters each had
/// `Argument list too long (os error 7)` abort the capture before any gate,
/// while `add -A`, `write-tree` and the unfiltered reads all succeeded. The
/// index is built with `update-index --index-info` over stdin — fixture
/// setup, not a staging privilege the worker has — and the read is the
/// production one. The files are not checked out: the read consults the
/// index, 13,000 paths of that length are what Linux's argument limit
/// needs, and a name of that length exceeds Windows' path limit on disk
/// (measured on the guest: `checkout-index` failed "Filename too long").
#[test]
fn the_resolved_conflict_read_passes_no_recorded_path_as_an_argument() {
    use std::io::Write as _;

    let fixture = Fixture::created("resolved-read-argument-limit");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let path = fixture.manager.slot_path(&slot);
    let with_input = |args: &[&str], bytes: &[u8]| -> Vec<u8> {
        let mut child = std::process::Command::new("git")
            .arg("-C")
            .arg(&path)
            .args(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("fixture git starts");
        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(bytes)
            .expect("fixture input");
        let output = child.wait_with_output().expect("fixture git ends");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    let blobs: Vec<String> = ["ancestor\n", "ours\n", "theirs\n"]
        .iter()
        .map(|content| {
            String::from_utf8(with_input(
                &["hash-object", "-w", "--stdin"],
                content.as_bytes(),
            ))
            .expect("an object id")
            .trim()
            .to_owned()
        })
        .collect();
    let resolved_blob = blobs.get(1).expect("three blobs").clone();
    const COUNT: usize = 13_000;
    let paths: Vec<String> = (0..COUNT)
        .map(|i| format!("conflicts/{i:05}_{}.txt", "x".repeat(160)))
        .collect();
    let mut records = Vec::new();
    for name in &paths {
        for (stage, blob) in blobs.iter().enumerate() {
            records.extend_from_slice(format!("100644 {blob} {}\t{name}\0", stage + 1).as_bytes());
        }
    }
    with_input(&["update-index", "-z", "--index-info"], &records);
    records.clear();
    for name in &paths {
        records.extend_from_slice(format!("100644 {resolved_blob} 0\t{name}\0").as_bytes());
    }
    with_input(&["update-index", "-z", "--index-info"], &records);
    fixture
        .manager
        .candidate_write_tree(&mut NoHooks, &slot)
        .expect("`write-tree` handles this index");
    assert!(
        fixture
            .manager
            .unresolved_conflicts(&slot)
            .expect("the unmerged read")
            .is_empty()
    );
    let recorded = git_out(&path, &["ls-files", "--resolve-undo", "-z"]);
    assert!(recorded.status.success());
    assert_eq!(
        parsers::stage_record_paths(&recorded.stdout).len(),
        COUNT * 3
    );
    let read = fixture.manager.resolved_conflicts(&slot).expect(
        "the read of what the index resolved and still holds passes no path as an argument",
    );
    assert_eq!(read.len(), COUNT);
    assert_eq!(read.first(), paths.first());
}

/// The recorded base is honoured **after the worktree's HEAD has moved off
/// it** (`PR5-WORKSPACE-038`).
///
/// `path_policy.actual` specifies `git diff-tree -r -z -M --name-status
/// base tree` — a diff between two *recorded* values. Every other fixture
/// in this file leaves the worktree checked out at exactly the base it then
/// passes, so `diff --cached <base>` and a bare `diff --cached` name the
/// same diff and a primitive that had quietly stopped honouring its
/// argument was indistinguishable from one that honoured it. Nothing here
/// asserts a spelling; it moves the one variable the two readings disagree
/// about and checks the answer.
#[test]
fn changed_paths_honour_the_recorded_base_after_head_has_moved_off_it() {
    let fixture = Fixture::created("changed-paths-moved-head");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let path = fixture.manager.slot_path(&slot);
    fs::write(path.join("staged.rs"), "fn main() {}\n").expect("add");
    fixture
        .manager
        .candidate_stage(&mut NoHooks, &slot, &[])
        .expect("stage");

    // Move the worktree's HEAD to the seed, keeping the index. `head` is
    // still the recorded base; HEAD is now `seed`, one commit behind it.
    git(&path, &["reset", "-q", "--soft", &fixture.seed]);
    assert_eq!(
        git(&path, &["rev-parse", "HEAD"]),
        fixture.seed,
        "the worktree's HEAD really moved off the recorded base"
    );
    assert_ne!(fixture.seed, fixture.head, "the two must differ at all");

    let against_base: Vec<String> = fixture
        .manager
        .changed_paths(&slot, &fixture.head)
        .expect("capture")
        .prefixes()
        .expect("decoded")
        .iter()
        .map(|path| path.as_str().to_owned())
        .collect();
    assert_eq!(
        against_base,
        vec!["staged.rs".to_owned()],
        "the diff is against the recorded base, not against wherever HEAD is now"
    );

    // And the two readings really are different here, so the assertion
    // above is not passing for want of a distinction: `b.txt` arrived
    // between the seed and the base, so a HEAD-relative diff carries it.
    let head_relative = git(&path, &["diff", "--cached", "--name-only"]);
    let head_relative: Vec<&str> = head_relative.lines().collect();
    assert!(
        head_relative.contains(&"b.txt"),
        "the fixture does not separate the two readings: {head_relative:?}"
    );
}

#[test]
fn changed_paths_come_from_the_index_of_the_recorded_worktree() {
    let fixture = Fixture::created("changed-paths");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let path = fixture.manager.slot_path(&slot);
    fs::write(path.join("a.txt"), "changed\n").expect("edit");
    fs::create_dir_all(path.join("nested")).expect("nested");
    fs::write(path.join("nested/new.rs"), "fn main() {}\n").expect("add");
    fixture
        .manager
        .candidate_stage(&mut NoHooks, &slot, &[])
        .expect("stage");

    let captured = fixture
        .manager
        .changed_paths(&slot, &fixture.head)
        .expect("capture");
    let paths: Vec<&str> = captured
        .prefixes()
        .expect("decoded")
        .iter()
        .map(GitPath::as_str)
        .collect();
    assert_eq!(paths, vec!["a.txt", "nested/new.rs"]);
}

/// The same claim against **real Git**, over the change kinds the previous
/// test does not contain.
///
/// `PR5-CORRECTNESS-005`: the shipped invocation was `--name-only`, and
/// rename detection is Git's default — so a staged rename produced the
/// destination alone and the source, which another owner may hold a lease
/// on, silently left the region. That coverage held "one modification and
/// one addition", the two kinds where every invocation agrees.
///
/// Four kinds here, and the expected list is written out rather than
/// derived: a rename (two endpoints), a deletion, an addition, and a
/// modification. The rename is made by moving the file on disk and staging
/// through the production funnel, so detection is Git's decision at diff
/// time and not something the fixture asserted into being — which is also
/// why the record is checked to really be an `R`.
#[test]
fn every_change_kind_reaches_the_region_including_both_rename_endpoints() {
    let fixture = Fixture::created("changed-paths-kinds");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let path = fixture.manager.slot_path(&slot);

    // A base inside the worktree holding one file of each kind's
    // pre-state, so all four kinds can be produced against one commit.
    fs::write(path.join("kept.txt"), "before\n").expect("kept");
    fs::write(path.join("doomed.txt"), "doomed\n").expect("doomed");
    fs::write(path.join("moved.txt"), "moved\n").expect("moved");
    git(&path, &["add", "-A"]);
    git(&path, &["commit", "-q", "-m", "the base for this diff"]);
    let base = git(&path, &["rev-parse", "HEAD"]);

    // moved.txt -> archive/moved.txt, byte-identical: 100% similarity.
    fs::create_dir_all(path.join("archive")).expect("archive dir");
    fs::rename(path.join("moved.txt"), path.join("archive/moved.txt")).expect("move");
    fs::remove_file(path.join("doomed.txt")).expect("delete");
    fs::write(path.join("added.rs"), "fn main() {}\n").expect("add");
    fs::write(path.join("kept.txt"), "after\n").expect("modify");

    fixture
        .manager
        .candidate_stage(&mut NoHooks, &slot, &[])
        .expect("stage");

    // Git really did detect a rename here, rather than reporting a delete
    // and an add — otherwise this fixture would pass under `--name-only`
    // too and would be witnessing nothing.
    let records = git(&path, &["diff", "--cached", "--name-status", "-M", &base]);
    assert!(
        records.contains("R100\tmoved.txt\tarchive/moved.txt"),
        "the fixture must contain a *detected* rename, or it tests nothing: {records}"
    );

    let captured = fixture
        .manager
        .changed_paths(&slot, &base)
        .expect("capture");
    let paths: Vec<&str> = captured
        .prefixes()
        .expect("decoded")
        .iter()
        .map(GitPath::as_str)
        .collect();
    assert_eq!(
        paths,
        vec![
            "added.rs",
            "archive/moved.txt",
            "doomed.txt",
            "kept.txt",
            "moved.txt",
        ],
        "both rename endpoints, the deletion, the addition and the modification"
    );
}

/// `candidate_diff` produces the text a reviewer judges, and until this sweep
/// **nothing in this suite asserted anything about it**: its one appearance in
/// this file is the hostile-slot-name grid above, where every call is expected
/// to fail, so a body returning `Err` for every slot passed this module's
/// whole suite. What caught that mutation crate-wide was
/// `engine::topology::recover`'s driver tests, fourteen of which went red —
/// two modules away, and for reasons that say nothing about the diff. §12 asks
/// for the lowest layer that can observe the failure, and the three claims
/// below are not observable there at all.
///
/// Three claims, one fixture, each with the mutation it is witnessed against:
///
/// * **The recorded objects, not the world.** The worktree's HEAD is moved off
///   the recorded parent first, exactly as
///   `changed_paths_honour_the_recorded_base_after_head_has_moved_off_it` moves
///   it, and the two readings are proved to differ before the answer is read.
///   Witnessed against a body that diffs from current HEAD: `b.txt` arrived
///   between the seed and the base, so that diff carries it and this one
///   must not.
/// * **`--binary`.** Witnessed against dropping it from
///   [`crate::workspace::REVIEW_DIFF_FLAGS`]: Git then says "Binary files …
///   differ", which is not a patch a reviewer or `classify::diff_failure` can
///   read.
/// * **Colour suppression.** The repository is configured `color.ui=always`,
///   which is exactly the operator config the flag list exists to defeat, and
///   `WorkspaceManager::command` sets no colour option of its own. The witness
///   is dropping **both** `-c color.ui=false` and `--no-color`, and it is
///   stated as a pair on purpose: dropping either alone leaves the other
///   suppressing colour, and a claim measured against a mutation that does not
///   bite is not a measurement. Witnessed against dropping the pair: the diff
///   comes back carrying escape codes.
///
/// `--no-ext-diff` and `--no-textconv` need an external program or a
/// `.gitattributes` filter to observe; they are a deferred row rather than
/// half a test.
///
/// Each mutation above was run against **master's whole crate suite**, which
/// passed all 1,903 tests under every one of them.
#[test]
fn the_candidate_diff_is_of_the_recorded_objects_and_survives_operator_diff_config() {
    let fixture = Fixture::created("candidate-diff");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let path = fixture.manager.slot_path(&slot);

    // The operator config the shared flag list is there to defeat.
    git(&fixture.base, &["config", "color.ui", "always"]);

    fs::write(path.join("a.txt"), "changed\n").expect("a text edit");
    // A NUL in the first bytes is what makes Git call a file binary.
    fs::write(path.join("bin.dat"), [0_u8, 1, 2, 0xff]).expect("a binary file");
    fixture
        .manager
        .candidate_stage(&mut NoHooks, &slot, &[])
        .expect("stage");
    let tree = fixture
        .manager
        .candidate_write_tree(&mut NoHooks, &slot)
        .expect("write-tree");

    // **Both** recorded arguments are moved off the world, because each has
    // its own way of being ignored.
    //
    // HEAD moves off the recorded parent: that separates a body honouring
    // `parent` from one re-reading HEAD.
    git(&path, &["reset", "-q", "--soft", &fixture.seed]);
    assert_eq!(
        git(&path, &["rev-parse", "HEAD"]),
        fixture.seed,
        "the worktree's HEAD really moved off the recorded base"
    );
    // And the **index** moves off the recorded tree (PR #136 pass 1,
    // finding 1). `reset --soft` deliberately leaves the index equal to the
    // tree just captured, so with only the step above a body that ignored
    // `tree` and ran `git diff --cached <parent> --` produced byte-identical
    // output and passed every assertion here. Staging one more file after the
    // capture is what makes the argument the only route to the expected
    // answer. The harm it stands for is `DESIGN.md` §14's exact-tree
    // guarantee: the index moves on after a capture, and a reviewer shown the
    // index is shown a tree the candidate does not commit.
    fs::write(path.join("after-capture.txt"), "staged after the capture\n")
        .expect("a file staged after the tree was captured");
    git(&path, &["add", "after-capture.txt"]);

    // The premises, asserted before the answer is read, so neither
    // discriminator can quietly stop discriminating.
    assert_ne!(
        git(&path, &["write-tree"]),
        tree,
        "the index must no longer hold the recorded tree, or `tree` is not the only \
         way to the expected diff"
    );
    let from_index = git(&path, &["diff", "--cached", "--name-only", &fixture.head]);
    assert!(
        from_index.contains("after-capture.txt"),
        "a body reading the index rather than the recorded tree would carry \
         after-capture.txt: {from_index}"
    );
    assert!(
        git(&path, &["diff", "--name-only", &fixture.seed, &tree]).contains("b.txt"),
        "and a body reading current HEAD rather than the recorded parent would carry b.txt"
    );

    let diff = fixture
        .manager
        .candidate_diff(&slot, &fixture.head, &tree)
        .expect("the diff of the recorded objects");

    assert!(
        !diff.contains("after-capture.txt"),
        "the diff is of the recorded tree, not of whatever the index holds now: {diff}"
    );
    assert!(
        !diff.contains("b.txt"),
        "the diff is against the recorded parent, not against wherever HEAD is now: {diff}"
    );
    assert!(
        diff.contains("a/a.txt") && diff.contains("+changed"),
        "and it carries the edit it was asked for: {diff}"
    );
    assert!(
        diff.contains("GIT binary patch"),
        "a binary file reaches the reviewer as a patch, not as \"Binary files … differ\": \
         {diff}"
    );
    assert!(
        !diff.contains('\u{1b}'),
        "a configured `color.ui=always` must not reach the text a gate reads: {diff:?}"
    );
}

#[cfg(unix)]
#[test]
fn a_repository_path_a_string_cannot_carry_makes_the_region_repo_wide() {
    use std::os::unix::ffi::OsStrExt as _;
    let fixture = Fixture::created("nonutf8-paths");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let path = fixture.manager.slot_path(&slot);
    let hostile = path.join(OsStr::from_bytes(b"bad-\xff\xfe.txt"));
    if fs::write(&hostile, "bytes\n").is_err() {
        // A filesystem that refuses the name cannot host the fixture; the
        // pure-byte case above still covers the decision.
        return;
    }
    fixture
        .manager
        .candidate_stage(&mut NoHooks, &slot, &[])
        .expect("stage");
    assert!(
        fixture
            .manager
            .changed_paths(&slot, &fixture.head)
            .expect("capture")
            .is_repo_wide(),
        "a path no string can carry makes the region repo-wide rather than shorter"
    );
}

// -----------------------------------------------------------------------
// The Object group: rows, IdUnread, and the residue classifier
// -----------------------------------------------------------------------

/// `slice_contract.proof_tests[7]`: "after each creation primitive the
/// object is referenced by exactly the row `row()` names (index/HEAD
/// inspection; fsck for R27)".
///
/// The expected row per site comes from the frozen `ObjectSite::row()`, and
/// the *observation* comes from Git — index, HEAD, or `fsck`. The two are
/// independent: nothing here asks the site what it expects and then asks it
/// again what it found.
#[test]
fn after_each_object_primitive_the_object_is_referenced_by_the_row_row_names() {
    let fixture = Fixture::created("object-rows");
    let mut checked = Vec::new();

    // R9: Object.CandidateStage — blobs behind the task worktree index.
    let task = fixture.add_task(&mut NoHooks, "alpha", 1);
    let task_path = fixture.manager.slot_path(&task);
    fs::write(task_path.join("staged.txt"), "staged\n").expect("edit");
    let blob = git(&task_path, &["hash-object", "staged.txt"]);
    fixture
        .manager
        .candidate_stage(&mut NoHooks, &task, &[])
        .expect("stage");
    assert_eq!(ObjectSite::CandidateStage.row(), ResourceRow::R9);
    assert!(
        git(&task_path, &["ls-files", "-s"]).contains(&blob),
        "the staged blob is referenced by the task worktree index"
    );
    assert!(
        !unreachable_objects(&task_path)
            .expect("fsck")
            .contains(&blob),
        "so it is not R27"
    );
    checked.push(ObjectSite::CandidateStage);

    // R9: Object.CandidateWriteTree — trees behind that index's cache-tree.
    let tree = fixture
        .manager
        .candidate_write_tree(&mut NoHooks, &task)
        .expect("write-tree");
    assert_eq!(ObjectSite::CandidateWriteTree.row(), ResourceRow::R9);
    assert!(
        !unreachable_objects(&task_path)
            .expect("fsck")
            .contains(&tree),
        "the tree is reachable through the index's cache-tree extension: R9, not R27"
    );
    checked.push(ObjectSite::CandidateWriteTree);

    // R27: Object.SnapshotCommitTree — unreferenced until Snapshot.Add.
    let ephemeral = fixture
        .manager
        .snapshot_commit_tree(&mut NoHooks, &tree, &fixture.head)
        .expect("ephemeral commit");
    assert_eq!(ObjectSite::SnapshotCommitTree.row(), ResourceRow::R27);
    assert!(
        unreachable_objects(&fixture.base)
            .expect("fsck")
            .contains(&ephemeral),
        "the ephemeral commit is unreferenced: R27"
    );
    checked.push(ObjectSite::SnapshotCommitTree);

    // R27: Object.CandidateCommitTree — unreferenced until the pin.
    let candidate = fixture
        .manager
        .candidate_commit_tree(&mut NoHooks, &tree, &fixture.head, "candidate")
        .expect("candidate commit");
    assert_eq!(ObjectSite::CandidateCommitTree.row(), ResourceRow::R27);
    assert!(
        unreachable_objects(&fixture.base)
            .expect("fsck")
            .contains(&candidate),
        "the candidate commit is unreferenced: R27"
    );
    // …and R23 once pinned, which is the row that then accounts for it.
    fixture
        .manager
        .create_ref_zero_old(
            &mut NoHooks,
            RefSite::PinCandidatePrepared,
            "refs/upstroke/runs/run-1/candidate-prepared/kalpha/1",
            &candidate,
        )
        .expect("pin");
    assert_eq!(RefSite::PinCandidatePrepared.row(), ResourceRow::R23);
    assert!(
        !unreachable_objects(&fixture.base)
            .expect("fsck")
            .contains(&candidate),
        "the pin moves it out of R27 and into the row that references it"
    );
    checked.push(ObjectSite::CandidateCommitTree);

    // R10: Object.ProposalCherryPick — through the staging HEAD.
    let staging = Slot::Staging { sequence: 1 };
    fixture
        .manager
        .write_intent(&mut NoHooks, &staging)
        .expect("staging intent");
    let staging_path = fixture
        .manager
        .add_worktree(&mut NoHooks, &staging, &fixture.head)
        .expect("staging worktree");
    let proposal = fixture
        .manager
        .proposal_cherry_pick(&mut NoHooks, &staging, &fixture.side)
        .expect("cherry-pick");
    assert_eq!(ObjectSite::ProposalCherryPick.row(), ResourceRow::R10);
    assert_eq!(
        git(&staging_path, &["rev-parse", "HEAD"]),
        proposal,
        "the proposal commit is the staging worktree's HEAD"
    );
    assert!(
        !unreachable_objects(&staging_path)
            .expect("fsck")
            .contains(&proposal),
        "so it is not R27 while the staging worktree exists"
    );
    checked.push(ObjectSite::ProposalCherryPick);

    // R9: Object.RepairMaterialize — merge objects behind the repair index.
    let repair = fixture.add_task(&mut NoHooks, "repair", 1);
    let repair_path = fixture.manager.slot_path(&repair);
    fixture
        .manager
        .repair_materialize(&mut NoHooks, &repair, &fixture.side)
        .expect("materialize");
    assert_eq!(ObjectSite::RepairMaterialize.row(), ResourceRow::R9);
    assert!(
        index_differs_from_head(fixture.manager.base(), &repair_path).expect("index"),
        "the materialization is staged in the repair worktree's index"
    );
    let materialized = git(&repair_path, &["rev-parse", ":c.txt"]);
    assert!(
        !unreachable_objects(&repair_path)
            .expect("fsck")
            .contains(&materialized),
        "index-referenced, so R9 rather than R27"
    );
    checked.push(ObjectSite::RepairMaterialize);

    residue_and_locks::assert_object_row_coverage(checked);

    // The scrub releases what the worktree held — and `cleanup` states the
    // disjunction the release obeys: "objects released to R27 **or
    // accounted by the candidate pin/ref**". Both halves are asserted,
    // because a test that checked only the first would be measuring
    // whichever half the fixture happened to build.
    fixture
        .manager
        .remove_worktree(&mut NoHooks, &task)
        .expect("scrub");
    assert!(
        !unreachable_objects(&fixture.base)
            .expect("fsck")
            .contains(&blob),
        "the staged blob is in the candidate commit's tree, so the candidate-prepared pin \
             (R23) still accounts for it after the scrub"
    );
    fixture
        .manager
        .delete_ref_expected_old(
            &mut NoHooks,
            RefSite::DeleteCandidatePin,
            "refs/upstroke/runs/run-1/candidate-prepared/kalpha/1",
            &candidate,
        )
        .expect("prune the pin expected-old");
    assert!(
        unreachable_objects(&fixture.base)
            .expect("fsck")
            .contains(&blob),
        "and once no pin or ref references it, it is R27"
    );
    fixture
        .manager
        .remove_worktree(&mut NoHooks, &staging)
        .expect("reclaim staging");
    assert!(
        unreachable_objects(&fixture.base)
            .expect("fsck")
            .contains(&proposal),
        "and removing the staging worktree releases the proposal objects"
    );
}

/// The abort half, in a child process. `Injection::Kill` calls
/// `std::process::abort` on purpose — a coordinator that died running
/// destructors would not be the thing under test — so the only way to
/// observe it is from outside.
#[test]
fn a_kill_at_id_unread_aborts_before_the_id_is_recorded() {
    let tree = scratch("id-unread-kill");
    let record = tree.path().join("record");
    let helper = Command::new(std::env::current_exe().expect("test binary"))
        .args([
            "--exact",
            "workspace_manager::tests::id_unread_kill_helper",
            "--ignored",
            "--nocapture",
        ])
        .env(ID_UNREAD_RECORD, &record)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .expect("run the helper");
    // **The oracle is the abort's own signature, not `!success()`**, which is
    // what `fixture::died_by_abort` exists to say and what this call site said
    // for itself until this sweep. The helper ends in `unreachable!`, so a
    // `Kill` that stopped killing leaves it panicking: the harness reports a
    // failed test and exits 101, `!success()` is true, and every assertion
    // below still holds — the commit-tree the helper then completes writes an
    // unreferenced object, which is `Internal` for a target with no recorded
    // id. Witnessed: with `Injection::Kill` replaced by `Injection::Proceed`
    // in `id_unread_kill_helper`, this test passed.
    assert!(
        died_by_abort(&helper.status),
        "the helper must die at the point by `std::process::abort`, not reach its own \
         `unreachable!` and panic: {:?}",
        helper.status
    );
    // **And it must be an abort by this platform's own measure, not merely
    // an exit that is neither success nor a panic** (PR #136 pass 2,
    // finding 2). Until #292, `died_by_abort` named `SIGABRT` on Unix but was
    // a negation on Windows — unsuccessful and not the panic's 101 — and a
    // negation accepts far too much: change only the Windows arm of
    // `Injection::Kill` from `abort()` to `process::exit(1)` and the helper
    // still dies at `IdUnread`, still leaves the object, and still satisfies
    // every assertion here. Its Windows arm now names the status an abort
    // exits with there; this comparison stays beside it.
    //
    // It **measures** that status rather than naming it. This runs one child
    // whose whole body is `std::process::abort()`, on this machine, moments
    // before the comparison — so the oracle is the exit status an abort
    // actually produces here, and `exit(1)` is not equal to it on either
    // platform.
    let aborted = run_kill_child(
        "workspace_manager::tests::abort_probe_helper",
        &[(ABORT_PROBE, std::ffi::OsStr::new("1"))],
    );
    assert!(
        died_by_abort(&aborted),
        "the probe must itself look like an abort, or it is measuring nothing: {aborted:?}"
    );
    assert!(
        same_end(&helper.status, &aborted),
        "the helper ended {:?}, and an abort on this platform ends {aborted:?}; those are \
         different ends, so what killed it was not `std::process::abort`",
        helper.status
    );
    let written = fs::read_to_string(&record).expect("the helper recorded its repository");
    let mut lines = written.lines();
    let repository = PathBuf::from(lines.next().expect("repository path"));
    let tree = lines.next().expect("tree").to_owned();

    residue_and_locks::assert_id_unread_residue(&repository, &tree);
    let _ = fs::remove_dir_all(repository.parent().unwrap_or(&repository));
}

/// Abort, so a parent can measure what this platform's
/// [`std::process::abort`] looks like from outside instead of describing it.
#[test]
#[ignore = "subprocess helper"]
fn abort_probe_helper() {
    if std::env::var_os(ABORT_PROBE).is_none() {
        return;
    }
    std::process::abort();
}

/// Exit 1, which is what the mutation pass 2 named turns an abort into.
#[test]
#[ignore = "subprocess helper"]
fn exit_one_probe_helper() {
    if std::env::var_os(EXIT_ONE_PROBE).is_none() {
        return;
    }
    std::process::exit(1);
}

/// Exit 134, the number a shell gives a death by `SIGABRT`, which is what
/// #292's review turned its kill children's aborts into.
#[test]
#[ignore = "subprocess helper"]
fn exit_134_probe_helper() {
    if std::env::var_os(EXIT_134_PROBE).is_none() {
        return;
    }
    std::process::exit(134);
}

/// Spawned by `a_kill_at_id_unread_aborts_before_the_id_is_recorded`.
#[test]
#[ignore = "subprocess helper"]
fn id_unread_kill_helper() {
    let Some(record) = std::env::var_os(ID_UNREAD_RECORD) else {
        return;
    };
    let fixture = Fixture::created("id-unread-helper");
    let tree = git(
        &fixture.base,
        &["rev-parse", &format!("{}^{{tree}}", fixture.head)],
    );
    fs::write(&record, format!("{}\n{tree}\n", fixture.base.display()))
        .expect("record the repository before dying");
    let manager = fixture.manager.clone();
    let head = fixture.head.clone();
    // Keep the repository: the parent inspects it after this process dies,
    // and `Fixture`'s destructor would remove it — which is also exactly
    // what an aborting process does not run.
    std::mem::forget(fixture);

    struct KillAtIdUnread;
    impl EffectHooks for KillAtIdUnread {
        fn phase(&mut self, _site: EffectSiteId, phase: HookPhase) -> Injection {
            match phase {
                HookPhase::Point {
                    point: SubEffectPoint::IdUnread,
                    ..
                } => Injection::Kill,
                _ => Injection::Proceed,
            }
        }

        fn refusal_cause(&self) -> Option<String> {
            None
        }
    }
    let _ = manager.candidate_commit_tree(&mut KillAtIdUnread, &tree, &head, "candidate");
    unreachable!("the funnel aborts at IdUnread");
}

// -----------------------------------------------------------------------
// The residue classifier: totality, elements, and kill sampling
// -----------------------------------------------------------------------

/// Write an object nothing references.
fn write_orphan(repository: &Path, content: &str) -> String {
    let mut child = Command::new("git")
        .arg("-C")
        .arg(repository)
        .args(["hash-object", "-w", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn git hash-object");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(content.as_bytes())
        .expect("feed the object");
    let output = child.wait_with_output().expect("hash-object");
    assert!(output.status.success());
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// Every residue name the classifier read went through `Path::exists`, which
/// answers `false` for a permission failure, a symlink loop and a transient
/// I/O error as well as for an absent name: a git dir this process could not
/// search classified as `None`, and `administrative_residue_at` called the
/// worktree quiescent. §7: only an actual not-found is absence, and a failed
/// inspection is an error naming the name. Evaluated on the Unix legs, where
/// a mode bit binds a non-root user.
///
/// `administrative_residue_at` is driven directly: its one caller,
/// `quiescence`, answers `Missing` for a git dir `git rev-parse` cannot read
/// before it reaches the residue read (the parent's fold, deferred to the
/// parent's sweep), so the error is not observable through it today.
///
/// Witnessed failing with `name_present` reduced to
/// `Ok(dir.join(name).exists())`: every assertion below then sees an answer.
#[cfg(unix)]
#[test]
fn a_git_dir_that_cannot_be_searched_is_an_error_and_not_an_absent_residue() {
    use std::os::unix::fs::PermissionsExt as _;
    let fixture = Fixture::created("residue-unsearchable");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let path = fixture.manager.slot_path(&slot);
    let git_dir = git_dir_of(&path)
        .expect("git dir")
        .expect("linked worktree");
    let lock = git_dir.join("index.lock");
    let _restore = RestoreMode {
        path: git_dir.clone(),
    };
    fs::set_permissions(&git_dir, fs::Permissions::from_mode(0o000)).expect("make it unsearchable");
    // The injection must bite: root, or a process holding CAP_DAC_OVERRIDE,
    // reads through a mode of 000, and this test would then measure nothing.
    assert!(
        fs::symlink_metadata(&lock)
            .is_err_and(|error| error.kind() != std::io::ErrorKind::NotFound),
        "prerequisite not met: the mode bit did not bind (running as root or with \
         CAP_DAC_OVERRIDE); this test needs an unprivileged user"
    );
    let site = EffectSiteId::Object(ObjectSite::CandidateStage);
    let target = ResidueTarget::new(&fixture.base).at(&path);

    let error = observed_residue_elements(site, &target)
        .expect_err("a name that cannot be inspected is not a name that is absent");
    assert!(
        matches!(&error, UpstrokeError::Io { path, .. } if path == &lock),
        "the error names the lock it could not inspect: {error}"
    );
    let error = classify_object_residue(site, &target)
        .expect_err("the classifier does not answer for a git dir it could not search");
    assert!(
        matches!(&error, UpstrokeError::Io { path, .. } if path == &lock),
        "the error names the lock it could not inspect: {error}"
    );
    let error = administrative_residue_at(&git_dir)
        .expect_err("an unsearchable git dir is not a quiescent one");
    assert!(
        matches!(&error, UpstrokeError::Io { path, .. } if path == &lock),
        "the error names the first name it could not inspect: {error}"
    );
}

/// The three adds read "populated" from `worktree.join(".git").exists()`, so
/// a pointer file a kill left empty, or one holding anything but a `gitdir:`
/// line, was the after phase. Populated means a git dir is behind the
/// pointer as `git_dir_of` reads it, and its absence, with the worktree
/// registered, is the `RegisteredUnpopulatedWorktree` the site registers.
///
/// Both arms read `add_state`, one reading with the after phase and the
/// element as its two states. Witnessed failing with `add_state`'s git-dir
/// read restored to `worktree.join(".git").exists()` (the classifier answers
/// `After` for the rewritten pointers), with its `initializing` check dropped
/// (`After` under the lock), and with the after arm reading `Unpopulated`
/// (every populated control answers `Internal`).
#[test]
fn a_git_pointer_that_names_no_git_dir_is_a_registered_unpopulated_worktree() {
    let fixture = Fixture::created("residue-empty-pointer");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let path = fixture.manager.slot_path(&slot);
    let site = EffectSiteId::Worktree(WorktreeSite::Add);
    let target = ResidueTarget::new(&fixture.base).at(&path);
    assert_eq!(
        classify(site, &target),
        ObjectResidue::After,
        "the control: a populated worktree is the after phase"
    );
    let pointer = path.join(".git");
    let original = fs::read(&pointer).expect("the pointer");
    for content in ["", "not a pointer\n"] {
        fs::write(&pointer, content).expect("rewrite the pointer");
        assert!(
            pointer.exists(),
            "the name is still there; only what is behind it changed"
        );
        assert_eq!(
            classify(site, &target),
            ObjectResidue::Internal,
            "a pointer holding {content:?} names no git dir"
        );
        assert_eq!(
            observed_residue_elements(site, &target).expect("observe"),
            vec![ResidueElement::RegisteredUnpopulatedWorktree],
            "a pointer holding {content:?} names no git dir"
        );
    }

    // And the other unpopulated state: a populated checkout whose registration
    // still holds `git worktree add`'s `initializing` lock.
    fs::write(&pointer, original).expect("restore the pointer");
    assert_eq!(classify(site, &target), ObjectResidue::After, "restored");
    let admin = fixture
        .manager
        .revalidate_removal(&path)
        .expect("admin dir")
        .expect("the worktree is registered");
    fs::write(admin.join("locked"), "initializing\n").expect("hold the initializing lock");
    assert_eq!(
        classify(site, &target),
        ObjectResidue::Internal,
        "an initializing lock is Git's statement that the population did not finish"
    );
    assert_eq!(
        observed_residue_elements(site, &target).expect("observe"),
        vec![ResidueElement::RegisteredUnpopulatedWorktree]
    );
}

/// `name_present` reads the name's own metadata and does not follow a
/// symlink: these are names Git takes with `O_EXCL` and releases by
/// unlinking, so the name is the fact whatever it points at. The measurement
/// is executed here rather than quoted: with `index.lock` a dangling symlink,
/// `git add -A` fails with "File exists" (git 2.43). A metadata read that
/// followed the link would call that lock absent. A file link needs a
/// symlink, which the Windows guest's test user cannot create.
///
/// Witnessed failing with `symlink_metadata` replaced by `metadata` in
/// `name_present`.
#[cfg(unix)]
#[test]
fn a_dangling_index_lock_symlink_is_the_lock_git_sees() {
    let fixture = Fixture::created("residue-dangling-lock");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let path = fixture.manager.slot_path(&slot);
    let git_dir = git_dir_of(&path)
        .expect("git dir")
        .expect("linked worktree");
    let lock = git_dir.join("index.lock");
    std::os::unix::fs::symlink(git_dir.join("missing"), &lock).expect("plant the dangling link");
    assert!(fs::metadata(&lock).is_err(), "the link dangles");

    // The measurement: Git takes the name as the lock and refuses.
    fs::write(path.join("new"), "x\n").expect("something to stage");
    let output = git_out(&path, &["add", "-A"]);
    assert!(
        !output.status.success(),
        "`git add` must refuse under a surviving lock name"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("File exists"),
        "git names the lock as the reason: {stderr}"
    );

    let site = EffectSiteId::Object(ObjectSite::CandidateStage);
    let target = ResidueTarget::new(&fixture.base).at(&path);
    assert!(
        observed_residue_elements(site, &target)
            .expect("observe")
            .contains(&ResidueElement::IndexLock),
        "the dangling link is the lock"
    );
    assert_eq!(classify(site, &target), ObjectResidue::Internal);
    assert_eq!(
        administrative_residue_at(&git_dir).expect("read"),
        vec![ResidueElement::IndexLock]
    );
}

/// Drive one site through a state of each class, in the order
/// `[None, Internal, After]`.
///
/// A site with no arm here panics rather than being skipped: that is what
/// makes the domain the enum's rather than this function's.
fn observed_three_classes(site: EffectSiteId) -> [ObjectResidue; 3] {
    let tag = format!("total-{}", site.variant().to_lowercase());
    let fixture = Fixture::created(&tag);
    let base = fixture.base.clone();
    assert!(
        unreachable_objects(&base).expect("fsck").is_empty(),
        "the fixture must start with an empty R27, or `None` would be unobservable"
    );

    match site {
        EffectSiteId::Worktree(WorktreeSite::Add | WorktreeSite::AddStaging)
        | EffectSiteId::Snapshot(SnapshotSite::Add) => {
            let slot = match site {
                EffectSiteId::Worktree(WorktreeSite::Add) => fixture.task("alpha", 1),
                EffectSiteId::Worktree(WorktreeSite::AddStaging) => Slot::Staging { sequence: 1 },
                _ => Slot::Snapshot {
                    name: SnapshotName::gates(0, 1, 1),
                },
            };
            let path = fixture.manager.slot_path(&slot);
            let none = classify(site, &ResidueTarget::new(&base).at(&path));
            register_unpopulated(&fixture, &path);
            let internal = classify(site, &ResidueTarget::new(&base).at(&path));
            fixture
                .manager
                .remove_worktree(&mut NoHooks, &slot)
                .expect("clear the residue");
            // The intent is synced before the add — the add funnel refuses
            // otherwise, which is what makes an interrupted add reclaimable.
            fixture
                .manager
                .write_intent(&mut NoHooks, &slot)
                .expect("intent");
            fixture
                .manager
                .add_worktree(&mut NoHooks, &slot, &fixture.head)
                .expect("a completed add");
            let after = classify(site, &ResidueTarget::new(&base).at(&path));
            [none, internal, after]
        }
        EffectSiteId::Object(ObjectSite::CandidateStage) => {
            let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
            let path = fixture.manager.slot_path(&slot);
            fs::write(path.join("a.txt"), "edited\n").expect("unstaged change");
            let none = classify(site, &ResidueTarget::new(&base).at(&path));
            let git_dir = git_dir_of(&path).expect("git dir").expect("linked");
            // The Internal state is built so that `index.lock` is the ONLY
            // thing that makes it Internal: the edit is staged first, so
            // the index already reflects the working tree and the
            // unstaged-changes half of the after-phase says `After`. A
            // classifier that dropped the lock check would answer `After`
            // here — which is a real reachable state, a second `git add`
            // killed on an already-clean worktree — and a fixture that
            // left the change unstaged would confound the two
            // discriminators and stay green. Measured: this arm with the
            // change unstaged survives deleting the lock check from
            // `after_reference_present`.
            fixture
                .manager
                .candidate_stage(&mut NoHooks, &slot, &[])
                .expect("stage, so the index already reflects the tree");
            fs::write(git_dir.join("index.lock"), "").expect("plant the lock");
            let internal = classify(site, &ResidueTarget::new(&base).at(&path));
            fs::remove_file(git_dir.join("index.lock")).expect("clear the lock");
            fs::write(path.join("a.txt"), "edited again\n").expect("a second unstaged change");
            fixture
                .manager
                .candidate_stage(&mut NoHooks, &slot, &[])
                .expect("stage");
            let after = classify(site, &ResidueTarget::new(&base).at(&path));
            [none, internal, after]
        }
        EffectSiteId::Object(ObjectSite::CandidateWriteTree) => {
            let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
            let path = fixture.manager.slot_path(&slot);
            let none = classify(site, &ResidueTarget::new(&base).at(&path));
            write_orphan(&base, "an object nothing references\n");
            let internal = classify(site, &ResidueTarget::new(&base).at(&path));
            let tree = fixture
                .manager
                .candidate_write_tree(&mut NoHooks, &slot)
                .expect("write-tree");
            let after = classify(site, &ResidueTarget::new(&base).at(&path).published(&tree));
            [none, internal, after]
        }
        EffectSiteId::Object(ObjectSite::SnapshotCommitTree | ObjectSite::CandidateCommitTree) => {
            let none = classify(site, &ResidueTarget::new(&base));
            write_orphan(&base, "an object nothing references\n");
            let internal = classify(site, &ResidueTarget::new(&base));
            let tree = git(&base, &["rev-parse", &format!("{}^{{tree}}", fixture.head)]);
            let commit = if site == EffectSiteId::Object(ObjectSite::SnapshotCommitTree) {
                fixture
                    .manager
                    .snapshot_commit_tree(&mut NoHooks, &tree, &fixture.head)
                    .expect("ephemeral commit")
            } else {
                fixture
                    .manager
                    .candidate_commit_tree(&mut NoHooks, &tree, &fixture.head, "candidate")
                    .expect("candidate commit")
            };
            let after = classify(site, &ResidueTarget::new(&base).published(&commit));
            [none, internal, after]
        }
        EffectSiteId::Object(ObjectSite::ProposalCherryPick) => {
            let slot = Slot::Staging { sequence: 1 };
            fixture
                .manager
                .write_intent(&mut NoHooks, &slot)
                .expect("intent");
            let path = fixture
                .manager
                .add_worktree(&mut NoHooks, &slot, &fixture.head)
                .expect("staging worktree");
            let bare = ResidueTarget::new(&base).at(&path).from_base(&fixture.head);
            let none = classify(site, &bare);
            let git_dir = git_dir_of(&path).expect("git dir").expect("linked");
            fs::write(git_dir.join("CHERRY_PICK_HEAD"), &fixture.side).expect("plant");
            let internal = classify(site, &bare);
            fs::remove_file(git_dir.join("CHERRY_PICK_HEAD")).expect("clear");
            let proposal = fixture
                .manager
                .proposal_cherry_pick(&mut NoHooks, &slot, &fixture.side)
                .expect("cherry-pick");
            let after = classify(
                site,
                &ResidueTarget::new(&base)
                    .at(&path)
                    .from_base(&fixture.head)
                    .published(&proposal),
            );
            [none, internal, after]
        }
        EffectSiteId::Object(ObjectSite::RepairMaterialize) => {
            let slot = fixture.add_task(&mut NoHooks, "repair", 1);
            let path = fixture.manager.slot_path(&slot);
            let none = classify(site, &ResidueTarget::new(&base).at(&path));
            let git_dir = git_dir_of(&path).expect("git dir").expect("linked");
            fs::write(git_dir.join("index.lock"), "").expect("plant the lock");
            let internal = classify(site, &ResidueTarget::new(&base).at(&path));
            fs::remove_file(git_dir.join("index.lock")).expect("clear the lock");
            fixture
                .manager
                .repair_materialize(&mut NoHooks, &slot, &fixture.side)
                .expect("materialize");
            // Measured, git 2.43: `cherry-pick --no-commit` writes
            // **`MERGE_MSG`**, not `CHERRY_PICK_HEAD` — that file is only
            // set when the pick is going to commit. So the after phase of
            // this site reads the index, and a file the frozen element list
            // does register (`CHERRY_PICK_HEAD`) is one the real command
            // never leaves. It is still constructed synthetically, because
            // `ObjectSite::RepairMaterialize.residue_elements()` registers
            // it and PR3 froze that; it will simply never appear in a
            // sampled histogram. The funnel removes the `MERGE_MSG` (and
            // `AUTO_MERGE`) the pick did write, so the after phase is the
            // index and nothing `Worktree.Verify` reads as merge state.
            assert!(
                !git_dir.join("CHERRY_PICK_HEAD").exists(),
                "a successful `cherry-pick --no-commit` sets no CHERRY_PICK_HEAD"
            );
            assert!(
                !git_dir.join("MERGE_MSG").exists() && !git_dir.join("AUTO_MERGE").exists(),
                "the funnel clears the pick's state files: a completed materialization is \
                     quiescent at its base and a retained repair generation can verify"
            );
            let after = classify(site, &ResidueTarget::new(&base).at(&path));
            [none, internal, after]
        }
        other => panic!(
            "`{other}` registers a residue class and this grid has no arm for it; the domain \
                 is the frozen enums', not this function's"
        ),
    }
}

/// `command_internal_sub_effects`, synthetic half: "each residue element …
/// is constructed in a real temporary repository at the site's worktree,
/// `classify_object_residue` returns `Internal`, `Worktree.Verify` fails,
/// and the tabled recovery converges with fsck showing the objects
/// unreachable and untouched".
///
/// **The `Verify`-fails half is asserted where it holds and its negation
/// where it does not, and the partition is a count.**
/// [`element_breaks_quiescence`] carries the argument: an unreferenced
/// object and a Git temporary object file live in the shared object store,
/// are R27 — "Git's" — and are left by ordinary Git use, so a
/// `Worktree.Verify` that saw them would refuse to reuse an `OpenNoAttempt`
/// worktree in almost every real repository. Reported as a boundary, not
/// concealed as an omission.
#[test]
fn every_registered_residue_element_is_constructed_and_recovers() {
    let mut records: Vec<(EffectSiteId, SyntheticRecord)> = Vec::new();
    let mut quiescence_broken = 0usize;
    let mut object_store_only = 0usize;

    for site in residue_classified_sites() {
        for element in site.residue_elements() {
            let record = construct_and_recover(site, *element);
            assert!(record.constructed, "`{site}`/{element:?} was constructed");
            assert_eq!(
                record.classified,
                ObjectResidue::Internal,
                "`{site}`/{element:?} classifies Internal"
            );
            assert!(record.recovered, "`{site}`/{element:?} recovers");
            if element_breaks_quiescence(*element) {
                quiescence_broken += 1;
            } else {
                object_store_only += 1;
            }
            records.push((site, record));
        }
    }

    residue_and_locks::assert_synthetic_recovery(&records, quiescence_broken, object_store_only);

    // The synthetic half of the residue-class evidence, the tracked file the
    // sequential registry (`engine::topology::coverage`) embeds: one record
    // per (site, element), exactly what this test asserted above.
    // Deterministic by construction -- every field is what the assertions
    // required -- so unlike the histogram it is pinned rather than
    // machine-varying, and this test holds the tracked bytes to what it
    // constructed instead of rewriting them: an ordinary test that rewrote
    // a tracked input in place left a truncation window for the ordinary
    // coverage tests that read it (PR10's round-3 regression lens, P2), and
    // rewrote it on every machine. `UPSTROKE_REGENERATE_EFFECT_ARTIFACTS=1`
    // regenerates it, as it does the residue-class declarations.
    let sites: Vec<serde_json::Value> = residue_classified_sites()
        .iter()
        .map(|site| {
            serde_json::json!({
                "site": site.name(),
                "synthetic": records
                    .iter()
                    .filter(|(seen, _)| seen == site)
                    .map(|(_, record)| *record)
                    .collect::<Vec<SyntheticRecord>>(),
            })
        })
        .collect();
    let emitted = serde_json::to_string_pretty(&serde_json::json!({
        "note": "decisions.effect_site_inventory.outputs, the synthetic-construction half of \
                 the residue-class evidence: one record per (site, element) the frozen enums \
                 register, written by \
                 workspace_manager::tests::every_registered_residue_element_is_constructed_and_recovers \
                 from what it constructed, classified and recovered, and held to on every run. \
                 Deterministic, so it is pinned (regenerate with \
                 UPSTROKE_REGENERATE_EFFECT_ARTIFACTS=1); effects/sequential-registry.json \
                 embeds it.",
        "sites": sites,
    }))
    .expect("the synthetic evidence serializes");
    let tracked =
        Path::new(env!("CARGO_MANIFEST_DIR")).join(crate::effects::RESIDUE_SYNTHETIC_JSON);
    let generated = format!("{emitted}\n");
    if std::env::var_os(crate::effects::REGENERATE).is_some() {
        write_file(&tracked, generated.as_bytes());
    }
    let on_disk = fs::read_to_string(&tracked).unwrap_or_else(|error| {
        panic!(
            "{} is tracked; regenerate it with {}=1: {error}",
            crate::effects::RESIDUE_SYNTHETIC_JSON,
            crate::effects::REGENERATE
        )
    });
    assert_eq!(
        on_disk.replace("\r\n", "\n"),
        generated,
        "{} is stale against what this test constructed; regenerate it with {}=1",
        crate::effects::RESIDUE_SYNTHETIC_JSON,
        crate::effects::REGENERATE
    );
}

/// Construct one element at one site, classify it, check quiescence, and
/// run the tabled recovery.
fn construct_and_recover(site: EffectSiteId, element: ResidueElement) -> SyntheticRecord {
    let tag = format!("syn-{}-{element:?}", site.variant().to_lowercase());
    let fixture = Fixture::created(&tag);
    let base = fixture.base.clone();

    // The site's owning worktree, and the state in which its after-phase
    // reference is absent — which is the state the sentence is about.
    let (slot, path) = match site {
        EffectSiteId::Worktree(WorktreeSite::AddStaging)
        | EffectSiteId::Object(ObjectSite::ProposalCherryPick) => {
            let slot = Slot::Staging { sequence: 1 };
            fixture
                .manager
                .write_intent(&mut NoHooks, &slot)
                .expect("intent");
            let path = fixture.manager.slot_path(&slot);
            (Some(slot), path)
        }
        EffectSiteId::Snapshot(SnapshotSite::Add) => {
            let slot = Slot::Snapshot {
                name: SnapshotName::gates(0, 1, 1),
            };
            fixture
                .manager
                .write_intent(&mut NoHooks, &slot)
                .expect("intent");
            let path = fixture.manager.slot_path(&slot);
            (Some(slot), path)
        }
        EffectSiteId::Object(ObjectSite::SnapshotCommitTree | ObjectSite::CandidateCommitTree) => {
            (None, base.clone())
        }
        _ => {
            let slot = fixture.task("alpha", 1);
            fixture
                .manager
                .write_intent(&mut NoHooks, &slot)
                .expect("intent");
            let path = fixture.manager.slot_path(&slot);
            (Some(slot), path)
        }
    };

    // A populated worktree for every site whose residue lives inside one;
    // the three `Add` sites are about a worktree that was never populated.
    let is_add_site = matches!(
        site,
        EffectSiteId::Worktree(WorktreeSite::Add | WorktreeSite::AddStaging)
            | EffectSiteId::Snapshot(SnapshotSite::Add)
    );
    if let Some(slot) = slot.as_ref() {
        if is_add_site {
            register_unpopulated(&fixture, &path);
        } else {
            fixture
                .manager
                .add_worktree(&mut NoHooks, slot, &fixture.head)
                .expect("worktree");
            if site == EffectSiteId::Object(ObjectSite::CandidateStage) {
                // The after-phase reference of `git add -A` is an index that
                // reflects the working tree, so the interrupted prefix has
                // an unstaged change in it.
                fs::write(path.join("a.txt"), "edited\n").expect("unstaged change");
            }
        }
    }

    let object = construct_element(&fixture, &path, element);
    let target = ResidueTarget::new(&base).at(&path).from_base(&fixture.head);
    let classified = classify(site, &target);

    // The quiescence half, asserted in both directions.
    if let Some(slot) = slot.as_ref() {
        let verified = fixture
            .manager
            .verify_worktree(
                &mut NoHooks,
                slot,
                &Quiescence::AtBase(fixture.head.clone()),
            )
            .expect("verify");
        assert_eq!(
            verified.is_err(),
            element_breaks_quiescence(element),
            "`{site}`/{element:?}: Worktree.Verify must {} — see element_breaks_quiescence",
            if element_breaks_quiescence(element) {
                "fail"
            } else {
                "pass, because this element is R27 and Git's"
            }
        );
    }

    // The tabled recovery: the site's before-phase action. Forced removal
    // and a fresh add for a worktree site; nothing at all for the two
    // commit-tree sites, whose T-CAND-OBJ (a) action is "nothing to delete:
    // the unpinned object is left to Git".
    let before = unreachable_objects(&base).expect("fsck");
    let mut recovered = true;
    if let Some(slot) = slot.as_ref() {
        fixture
            .manager
            .remove_worktree(&mut NoHooks, slot)
            .expect("forced removal");
        fixture
            .manager
            .add_worktree(&mut NoHooks, slot, &fixture.head)
            .expect("recreate");
        recovered = fixture
            .manager
            .verify_worktree(
                &mut NoHooks,
                slot,
                &Quiescence::AtBase(fixture.head.clone()),
            )
            .expect("verify")
            .is_ok();
    }
    let after = unreachable_objects(&base).expect("fsck");
    if let Some(object) = object.as_deref() {
        assert!(
            before.iter().any(|id| id == object) && after.iter().any(|id| id == object),
            "fsck lists `{object}` unreachable before and after the recovery, untouched"
        );
    }
    assert!(
        before.iter().all(|id| after.contains(id)),
        "the recovery deletes no object: R27 is Git's"
    );

    SyntheticRecord {
        element,
        constructed: true,
        classified,
        recovered,
    }
}

/// Build one residue element in a real repository, returning the object id
/// when the element is one.
fn construct_element(fixture: &Fixture, path: &Path, element: ResidueElement) -> Option<String> {
    let git_dir = || {
        git_dir_of(path)
            .expect("git dir")
            .expect("the worktree has a git dir")
    };
    match element {
        ResidueElement::UnreferencedObject => Some(write_orphan(
            &fixture.base,
            "an object an interrupted command wrote\n",
        )),
        ResidueElement::TemporaryObjectFile => {
            // In a fan-out directory the store already holds, beside real
            // objects, where the common loose write leaves it. Planted at
            // the object root this exercised only the arm the scan always
            // had, and the grid the per-element evidence rests on stayed
            // green with the fan-out loop deleted
            // (`PR258-GRID-PLANTS-AT-THE-OBJECT-ROOT`).
            let objects = object_directory(&fixture.base).expect("object directory");
            fs::write(
                fan_out_directory(&objects).join("tmp_obj_synthetic"),
                b"partial",
            )
            .expect("temp object");
            None
        }
        ResidueElement::IndexLock => {
            fs::write(git_dir().join("index.lock"), "").expect("index.lock");
            None
        }
        ResidueElement::CherryPickHead => {
            fs::write(git_dir().join("CHERRY_PICK_HEAD"), &fixture.side).expect("plant");
            None
        }
        ResidueElement::MergeHead => {
            fs::write(git_dir().join("MERGE_HEAD"), &fixture.side).expect("plant");
            None
        }
        ResidueElement::MergeMsg => {
            fs::write(git_dir().join("MERGE_MSG"), "interrupted\n").expect("plant");
            None
        }
        ResidueElement::OrigHead => {
            fs::write(git_dir().join("ORIG_HEAD"), &fixture.head).expect("plant");
            None
        }
        ResidueElement::SequencerState => {
            let sequencer = git_dir().join("sequencer");
            fs::create_dir_all(&sequencer).expect("sequencer directory");
            fs::write(sequencer.join("todo"), "pick abc\n").expect("plant");
            None
        }
        // Already built by `register_unpopulated` before this is called:
        // the element *is* the state of the worktree, not a file added to
        // one.
        ResidueElement::RegisteredUnpopulatedWorktree => None,
    }
}

/// The frozen sample count, per site.
///
/// `command_internal_sub_effects`: "the Git child of the site is killed at
/// uncontrolled points through the process funnel across N runs (N frozen
/// per site in the registry …)". Eight, and the same for all four sampled
/// commands, because the claim each sample carries is per sample — "every
/// observed residue must classify into exactly one class and recover by the
/// classified action" — and is not a coverage claim about the classes. The
/// delays are a ladder across a *measured* uninterrupted run of the same
/// command in the same repository rather than a fixed duration, so the
/// sampler lands inside the command on a fast machine and on a slow one.
const SAMPLING_N: u32 = 8;

/// `slice_contract.proof_tests[7]`: "sampling harness kills the Git child
/// of `git add`, `write-tree`, `cherry-pick`, and `worktree add` across N
/// runs and every observed residue classifies into exactly one class and
/// recovers (histogram recorded; **Internal not required**)".
///
/// # The stability claim
///
/// This harness is nondeterministic by construction and the assertion is
/// chosen so that it is not: what is asserted is that **every** sample
/// classified into one of the three classes and recovered by that class's
/// tabled action, and that `unclassified == 0`. Which class a given sample
/// lands in is a race between the kill and Git, so the *counts* cannot be
/// asserted — a suite that required `Internal` would be red whenever the
/// machine was fast, and "no residue observed" is not a class.
///
/// # What the counts being unassertable does **not** excuse
///
/// It used to excuse two things, and `PR5-CONF-004` is both of them
/// (Fable's `PR5-CONF-002` is the same defect).
///
/// **The tally had no oracle.** `histogram.internal += 1` →
/// `histogram.none += 1` at the classifier's own match survived the whole
/// suite: every count moved, every assertion here was about the *total*, and
/// the total is invariant under a swap. So the observations are now kept
/// per sample and tallied a second time, here, by a different expression
/// over the same list — the two axes are the *classifier's answer* and *the
/// bucket it is counted in*, and only crossing them can see a bucket that is
/// counted under the wrong name.
///
/// **The histogram was never written down.** `outputs` requires, per site,
/// "sampling N **and observed-class histogram**", and
/// `effects/residue-classes.json` carried the N and not the histogram — its
/// own note conceded that the histogram "is printed … and is a property of
/// the machine, never asserted", which is a description of the omission
/// rather than a discharge of it. A byte-pinned artifact genuinely cannot
/// hold a machine-varying count, so the histogram goes to a **separate,
/// machine-varying evidence file**, this test writes it, and this test reads
/// it back: the record exists as a file a gate can collect, and the clause
/// is discharged by something other than stdout nobody keeps.
#[test]
fn sampled_git_child_kills_every_residue_classified_and_recovered() {
    let mut records = Vec::new();
    for site in SAMPLED_SITES {
        let run = sample_site(site);
        let record = run.record;
        println!(
            "residue sampling {site}: n={} none={} internal={} after={} unclassified={}",
            record.n,
            record.histogram.none,
            record.histogram.internal,
            record.histogram.after,
            record.unclassified
        );
        assert_eq!(record.n, SAMPLING_N);
        assert_eq!(
            run.observed.len(),
            SAMPLING_N as usize,
            "one observation per sample, or the tally below is over the wrong list"
        );

        // **The refusals first** (PR #136 pass 1, finding 2). A classifier
        // refusal becomes `None` in `observed`, so `tally` leaves it out of
        // every bucket and the histogram total falls short of `SAMPLING_N` —
        // which means the generic total assertion below fired first and the
        // words explaining *why* the classifier refused were never printed.
        // The diagnostic this sweep added was therefore unreachable on the
        // one failure it exists to diagnose. It is asserted here, before
        // anything derived from the tally, because a refusal is a different
        // failure from an unclassifiable residue and deserves to be reported
        // as itself.
        assert!(
            run.refusals.is_empty(),
            "{site}: the classifier refused {} of {SAMPLING_N} samples, which is not the \
                 same thing as a residue in no class — it is an inspection that failed, and \
                 the assertions below would have called it unclassified:\n{}",
            run.refusals.len(),
            // Displayed, not `{:?}`: each refusal carries its sample's report,
            // whose reflog bytes are already escaped, and debug formatting
            // would escape them a second time.
            run.refusals.join("\n")
        );

        // The independent tally. Not `tally()` again — a second call to the
        // code under test agrees with itself by construction — but a count
        // per class written out separately, so a bucket incremented under
        // the wrong name is a disagreement rather than an invisible swap.
        let counted = |wanted: ObjectResidue| -> u32 {
            u32::try_from(
                run.observed
                    .iter()
                    .filter(|sample| **sample == Some(wanted))
                    .count(),
            )
            .expect("a sample count fits in u32")
        };
        assert_eq!(
            (
                record.histogram.none,
                record.histogram.internal,
                record.histogram.after
            ),
            (
                counted(ObjectResidue::None),
                counted(ObjectResidue::Internal),
                counted(ObjectResidue::After)
            ),
            "{site}: the histogram does not count what the classifier answered: \
                 {:?}",
            run.observed
        );
        assert_eq!(
            record.histogram.total(),
            u64::from(SAMPLING_N),
            "every sample is accounted for by exactly one class"
        );
        assert_eq!(
            record.unclassified, 0,
            "an unclassifiable residue is durable state no tabled action recovers; a \
             classifier refusal reads the same here and is reported by its own assertion \
             above, which found none"
        );
        assert!(
            record.recovered,
            "every sample recovered by its classified action; at {site} these did not, \
                 each with its report taken before the recovery ran:\n{}",
            run.unrecovered.join("\n")
        );
        records.push((site, record, run.budget, run.replayed));
    }
    assert_eq!(
        records.len(),
        4,
        "the four commands the contract's proof_tests name"
    );

    // What was actually spawned, when the kill fired and what it did to the
    // child — counted independently of the site labels and of the
    // observation list; see `SAMPLED_LAUNCHES`. What is counted per command
    // SHAPE rather than per site record is counted so because "the Git
    // child of `git add`, `write-tree`, `cherry-pick`, and `worktree add`"
    // is a claim about four commands and a site label is not one: two sites
    // that sampled the same shape would leave four records and four labels
    // intact. The kill floor at the end is the one claim that is neither —
    // it is over the sampling as a whole, and only over kills that *landed*,
    // for the reason written there.
    {
        let log = SAMPLED_LAUNCHES.lock().expect("the launch log");
        assert_eq!(
            log.len(),
            4 * SAMPLING_N as usize,
            "every sampled site must launch exactly its frozen N children, \
                 and an observation is pushed whether or not one was"
        );
        let group_end = log
            .iter()
            .map(|launch| launch.group_ended)
            .max()
            .unwrap_or_default();
        println!(
            "residue sampling: every killed group was gone within {group_end:?} of its leader's \
             reap (the bound is {:?})",
            super::fixture::GROUP_END_BOUND
        );
        for (label, fixed) in [
            ("git add", WorkspaceManager::CANDIDATE_STAGE_ARGV[0]),
            (
                "git write-tree",
                WorkspaceManager::CANDIDATE_WRITE_TREE_ARGV[0],
            ),
            (
                "git cherry-pick",
                WorkspaceManager::PROPOSAL_CHERRY_PICK_ARGV[0],
            ),
            ("git worktree add", WorkspaceManager::WORKTREE_ADD_ARGV[0]),
        ] {
            let shape: Vec<&SampledLaunch> = log
                .iter()
                .filter(|launch| launch.argv[0] == fixed)
                .collect();
            let launched = shape.len();
            assert_eq!(
                launched, SAMPLING_N as usize,
                "{label}: the sampler launched it {launched} times, not N — the four \
                     command SHAPES are what the contract samples, not four site labels"
            );

            // The premise of every count below. A child that failed on its
            // own left the fixture's residue, not the kill's, and a reading
            // of the status loose enough to call that a kill would keep
            // counting kills after the kill was gone.
            let failed: Vec<Option<i32>> = shape
                .iter()
                .filter_map(|launch| match launch.end {
                    LaunchEnd::Failed(code) => Some(code),
                    LaunchEnd::Killed | LaunchEnd::Completed => None,
                })
                .collect();
            assert!(
                failed.is_empty(),
                "{label}: a sampled child neither died by the kill nor reached its \
                     own successful exit (codes {failed:?}) — what the classifier then \
                     saw is this fixture's failure, and no count of kills over these \
                     samples means anything"
            );

            // The rung each kill was **aimed at**.
            // `command_internal_sub_effects` (ii) says "killed at
            // **uncontrolled points** through the process funnel", and one
            // fixed delay is one point sampled N times: the ladder is that
            // clause, so it is asserted beside the kill rather than left to
            // the reader of `sample_site`.
            //
            // This is the aim and only the aim — `PR5-R5-001`. These are
            // the parameters the caller passed, so `sample_site` computing
            // a ladder is the whole of what they can witness: deleting the
            // wait before the kill from `kill_git_child` (then
            // `std::thread::sleep(after)`), which fires every kill at the
            // spawn instant and is the exact negation of the clause cited
            // above, left this list a perfect ladder and the suite green on
            // Linux and on the Windows guest. The two assertions after it
            // are over what the kills *did*.
            let delays: Vec<std::time::Duration> =
                shape.iter().map(|launch| launch.after).collect();
            assert!(
                delays.windows(2).all(|rungs| rungs[0] < rungs[1]),
                "{label}: the N kills must be aimed at N distinct, increasing points \
                     through the command, not at one point N times: {delays:?}"
            );

            // **A kill fired at every one of this command's children**
            // (`PR5-R5-002`). `slice_contract.proof_tests[8]` names four
            // commands — "the Git child of `git add`, `write-tree`,
            // `cherry-pick`, and `worktree add`" — and a floor over the
            // sampling as a whole discharges the clause for none of them:
            // guarding the kill with `if args[0] != "add"` left `git add`'s
            // eight children to reach their own exit 0, and the floor
            // below, the `Failed` arm above, the ladder and the whole suite
            // stayed green on both platforms.
            //
            // What is counted is kills **fired**, not kills that won their
            // race. Landing is a race against a command that may already
            // have finished — `git add` has measured 1 in 8 and 2 in 8, for
            // the reason written at the floor below — so a per-shape floor
            // on landings would stand on a margin of one or two samples and
            // would be red on the next machine. Firing is not a
            // race: the sampler either aimed a kill at this command's child
            // or it did not, N times, which is per command and exact.
            //
            // `fired` is written by `SampledChild::kill` itself, so an edit
            // that skips the kill skips the record with it. A count over
            // records written beside the call is what `PR5-R5-002` walked
            // past.
            let unfired = shape.iter().filter(|launch| launch.fired.is_none()).count();
            assert_eq!(
                unfired, 0,
                "{label}: {unfired} of this command's {launched} sampled children were \
                     never fired at — the contract names this command among the four whose \
                     Git child this harness kills, and a kill skipped for one of the four is \
                     invisible to every count taken over all four"
            );

            // **What the kill answered is recorded and printed, and not
            // asserted on** (PR #136 pass 3, finding 3). The assertion that
            // stood here paired a kill error with a `try_wait` taken
            // immediately before the kill, and the reviewer reproduced the
            // false green: on Unix an exited-but-unreaped child is a zombie,
            // `kill(SIGKILL)` on it returns **success**, and the wait reports
            // the child's own exit — so in the race window the error is empty,
            // this check passed, and another shape's kills satisfied the
            // global floor while this shape killed nothing. The claim in the
            // deleted comment that the race was "one-sided, a false red and
            // never a false green" was wrong.
            //
            // No third attempt is being made. Two observations taken at two
            // instants cannot decide this from inside the process, and the row
            // says what a sound version needs instead: the child watched from
            // outside it.
            let errors: Vec<&String> = shape
                .iter()
                .filter_map(|launch| launch.kill_error.as_ref())
                .collect();
            if !errors.is_empty() {
                println!("kill errors {label}: {errors:?}");
            }

            // **When each kill fired**, read off the clock by the kill
            // rather than off the delay the caller asked for
            // (`PR5-R5-001`). A kill cannot fire before the wait that
            // precedes it has elapsed, so with the ladder above this pins N
            // firings to N distinct, strictly increasing floors: the i-th
            // kill fired later than the rung the (i-1)-th was aimed at, and
            // no two of them can be the spawn instant. That is the
            // strongest statement available deterministically — a *ceiling*
            // on a firing would be an assertion about the scheduler — and
            // it is what the deleted wait destroys, since every kill then
            // fires within microseconds of its spawn.
            for launch in &shape {
                let fired = launch
                    .fired
                    .expect("every child was fired at, asserted just above");
                assert!(
                    fired >= launch.after,
                    "{label}: a kill fired {fired:?} after its child was spawned, sooner \
                         than the {:?} rung it was aimed at — a kill that does not wait its \
                         rung is the spawn instant sampled again, and the ladder above is \
                         then a ladder of nothing",
                    launch.after
                );
            }

            // How many of those N fired kills won their race with the
            // command. Machine-varying, so printed rather than asserted —
            // the same treatment, and for the same reason, as the class
            // histogram above. `git add` has measured 1/8 on Linux and on
            // the Windows guest and 2/8 on that same guest a run later; see
            // the floor below for why that number is reported, not required.
            let killed = shape
                .iter()
                .filter(|launch| launch.end == LaunchEnd::Killed)
                .count();
            println!("kill sampling {label}: killed {killed}/{launched}");
        }

        // **The kill itself** (`PR5-R4-001`), and the one assertion in this
        // test that a completed run does not also satisfy.
        //
        // Until this existed nothing here could tell a killed child from a
        // finished one. With `child.kill()` deleted the sampler still
        // spawned 4 × N children, `SAMPLED_LAUNCHES` still counted them,
        // every residue still classified into a legal class, recovery was
        // still idempotent and `effects/residue-histogram.json` was still
        // written and read back — recording *completion* residue under the
        // kill's name. Only the wait status changes, so only the wait
        // status can be the oracle.
        //
        // **Over the sampling as a whole, not per sample and not per
        // shape.** Per sample is wrong because a child that reaches its own
        // exit before its rung elapses is legal: the last rung is 8/9 of a
        // measured uninterrupted run and is meant to reach past the end of
        // a fast one. Per shape is wrong for a subtler reason — `git add`
        // measures **1** kill in 8 on Linux and on the Windows guest, and
        // **2** on that guest a run later, because `measure_budget`'s probe
        // writes the 1 200 blobs its samples then find already in the object
        // store. (The number moving between runs is the point, not a
        // correction to it: a floor set at either one is a floor on the
        // wrong side of the other on some machine.) Measured
        // outside this suite, same content in three worktrees of one
        // repository: 44 ms for the first `git add -A`, 10 ms and 9 ms for
        // the next two, with the loose-object count unmoved at 1 203. So
        // the samples run in about a fifth of the run their ladder is
        // scaled to, only the shortest rung lands inside them, and a
        // per-shape floor would be an assertion standing on a margin of one
        // sample — a red suite on the next machine rather than a stronger
        // proof. The per-shape counts are printed above so that margin
        // stays visible without being load-bearing.
        //
        // What discharges the **four-command** clause is therefore not this
        // floor — that was `PR5-R5-002` — but the per-shape firing count
        // above. The two are a pair, and each covers what the other cannot:
        // the firing count proves no command was skipped and could not tell
        // a kill from a call that recorded itself and threw its effect
        // away; this floor proves the kills are real and cannot tell which
        // of the four commands they reached.
        let killed = log
            .iter()
            .filter(|launch| launch.end == LaunchEnd::Killed)
            .count();
        // The floor is over every launch, so when it fails no shape killed
        // anything and each launch is one of a failing shape: each is
        // printed, its argv's first word naming its shape.
        assert!(
            killed > 0,
            "not one of the {} sampled Git children died by the kill — this harness \
                 sampled the residue its commands left when they FINISHED, and every \
                 other assertion in this test accepts that residue. Ends: {:?}\n\
                 Launches:\n{}",
            log.len(),
            log.iter().map(|launch| launch.end).collect::<Vec<_>>(),
            log.iter()
                .map(|launch| format!(
                    "  {}: after {:?}, fired {:?}, kill_error {:?}, end {:?}, group_ended {:?}",
                    launch.argv[0],
                    launch.after,
                    launch.fired,
                    launch.kill_error,
                    launch.end,
                    launch.group_ended
                ))
                .collect::<Vec<_>>()
                .join("\n")
        );
    }

    // The evidence file `outputs` asks for, written and then read back.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(crate::effects::RESIDUE_HISTOGRAM_JSON);
    let emitted = serde_json::to_string_pretty(&serde_json::json!({
        "note": "decisions.effect_site_inventory.outputs, the observed-class \
                     histogram half: written by \
                     workspace_manager::tests::sampled_git_child_kills_every_residue_\
                     classified_and_recovered on every run. Machine-varying by \
                     construction -- which class a sample lands in is a race between \
                     the kill and Git -- so it is emitted here rather than pinned into \
                     effects/residue-classes.json, which carries the declarations.",
        "sampling_n": SAMPLING_N,
        "sites": records
            .iter()
            .map(|(site, record, budget, replayed)| serde_json::json!({
                "site": site.name(),
                "n": record.n,
                // The timescale the kill ladder was cut from. A red run's
                // artifact carries it, and `UPSTROKE_RESIDUE_BUDGET_US` feeds it
                // back -- which is what makes this sampler reproducible, since
                // it has no seed and this duration is the only variance a
                // replay can pin. Firing times, Git's own progress, cache
                // state and scheduling still vary between runs.
                "budget_us": u64::try_from(budget.as_micros()).unwrap_or(u64::MAX),
                "budget_replayed": replayed,
                "none": record.histogram.none,
                "internal": record.histogram.internal,
                "after": record.histogram.after,
                "unclassified": record.unclassified,
                "recovered": record.recovered,
            }))
            .collect::<Vec<_>>(),
    }))
    .expect("the histogram serializes");
    fs::write(&path, emitted + "\n").expect("write the observed-class histogram");

    let back: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).expect("read the histogram back"))
            .expect("the emitted histogram parses");
    let sites = back["sites"].as_array().expect("a sites array");
    assert_eq!(sites.len(), 4, "one histogram per sampled site");
    for (entry, (site, record, budget, _)) in sites.iter().zip(&records) {
        assert_eq!(
            entry["site"],
            site.name(),
            "the sites are in sampling order"
        );
        let total = ["none", "internal", "after"]
            .iter()
            .map(|class| entry[*class].as_u64().expect("a count"))
            .sum::<u64>();
        assert_eq!(
            total,
            u64::from(SAMPLING_N),
            "{site}: the written histogram accounts for every sample"
        );
        assert_eq!(entry["unclassified"], record.unclassified);
        assert_eq!(
            entry["budget_us"].as_u64(),
            u64::try_from(budget.as_micros()).ok(),
            "{site}: the artifact must carry the timescale a replay needs, or a \
                 red CI run cannot be reproduced from it"
        );
    }
}

/// Kill the Git child of one site `SAMPLING_N` times and classify what is
/// left.
fn sample_site(site: EffectSiteId) -> SamplingRun {
    let tag = format!("sample-{}", site.variant().to_lowercase());
    let fixture = Fixture::created(&tag);
    let base = fixture.base.clone();
    let measured = measure_budget(site, &fixture);
    let replayed = replayed_budget(site);
    let budget = replayed.unwrap_or(measured);
    println!(
        "residue sampling {site}: budget={}us{} ladder={:?}",
        budget.as_micros(),
        if replayed.is_some() {
            format!(" (replayed; measured {}us)", measured.as_micros())
        } else {
            String::new()
        },
        (0..SAMPLING_N)
            .map(|run| budget
                .mul_f64(f64::from(run + 1) / f64::from(SAMPLING_N + 1))
                .as_micros())
            .collect::<Vec<_>>()
    );
    let mut observed: Vec<Option<ObjectResidue>> = Vec::new();
    let mut refusals: Vec<String> = Vec::new();
    let mut unrecovered: Vec<String> = Vec::new();
    let mut recovered = true;

    for run in 0..SAMPLING_N {
        let slot = sample_slot(site, &fixture, run);
        fixture
            .manager
            .write_intent(&mut NoHooks, &slot)
            .expect("intent");
        let path = fixture.manager.slot_path(&slot);
        if site != EffectSiteId::Worktree(WorktreeSite::Add) {
            fixture
                .manager
                .add_worktree(&mut NoHooks, &slot, &fixture.head)
                .expect("worktree");
            populate_for_sampling(site, &path);
        }

        let (args, cwd) = sampled_command(site, &fixture, &slot);
        let delay = budget.mul_f64(f64::from(run + 1) / f64::from(SAMPLING_N + 1));
        let kill = kill_git_child(
            &cwd,
            &args,
            delay,
            std::time::Instant::elapsed,
            std::thread::sleep,
            |launch| {
                SAMPLED_LAUNCHES
                    .lock()
                    .expect("the launch log")
                    .push(launch)
            },
        );

        let target = ResidueTarget::new(&base).at(&path).from_base(&fixture.head);
        // `.ok()` is what the tally needs, and it is not what a reader of a
        // red run needs: it folds "the classifier refused, and here is why"
        // into the same `None` as "this residue is in no class", and the
        // assertion those `None`s fail is worded for the second. §7 asks that
        // a discard be best-effort with defined observability, so the error's
        // own words are kept and go into that assertion's message.
        let classified = classify_object_residue(site, &target);
        let refusal = classified.as_ref().err().map(ToString::to_string);
        // Taken here, while the slot still exists: the recovery below
        // deletes it. Printed only by a refusal or a failed recovery.
        let report = report_sample(&fixture, &path, &kill, refusal.as_deref());
        if let Some(error) = &refusal {
            refusals.push(format!("run {run}: {error}\n{report}"));
        }
        observed.push(classified.ok());
        match recover_sample(&fixture, &slot) {
            Ok(true) => {}
            Ok(false) => {
                recovered = false;
                unrecovered.push(format!("run {run}: {report}"));
            }
            Err(RecoveryRefused::Forced(error)) => {
                panic!("forced removal converges: {error:?}\n{site} run {run}: {report}")
            }
            Err(RecoveryRefused::Intent(error)) => {
                panic!("intent removal converges: {error:?}\n{site} run {run}: {report}")
            }
        }
    }

    let (histogram, unclassified) = tally(&observed);
    SamplingRun {
        budget,
        replayed: replayed.is_some(),
        record: SamplingRecord {
            n: SAMPLING_N,
            histogram,
            unclassified,
            recovered,
        },
        observed,
        refusals,
        unrecovered,
    }
}

/// Enough work in the worktree that the sampled command has a middle to be
/// killed in: many files across many directories, so `git add` writes many
/// blobs and `write-tree` writes many trees.
fn populate_for_sampling(site: EffectSiteId, path: &Path) {
    if site == EffectSiteId::Object(ObjectSite::ProposalCherryPick) {
        return;
    }
    for directory in 0..60 {
        let bulk = path.join(format!("bulk{directory}"));
        fs::create_dir_all(&bulk).expect("bulk directory");
        for index in 0..20 {
            fs::write(
                bulk.join(format!("f{index}.txt")),
                format!("{directory}-{index}-{}", "x".repeat(2048)),
            )
            .expect("bulk file");
        }
    }
    if site == EffectSiteId::Object(ObjectSite::CandidateWriteTree) {
        // `write-tree` reads an index, so the bulk has to be in one.
        git(path, &["add", "-A"]);
    }
}

/// The Git child the sampler kills, wrapped so that **the kill records
/// itself**.
///
/// [`Self::kill`] is inherent, so `child.kill()` in `kill_git_child` is this
/// method and not [`Child::kill`], and the note that a kill ran is written
/// by the statement that runs it rather than beside it. Both of round 5's
/// surviving mutations are edits that stop a kill happening — one deletes
/// the wait before it, one skips it for a single command — and both walked
/// past records that were written whether the kill happened or not.
///
/// It is deliberately **blind to the command it is killing**: no argv
/// reaches it, so the per-command firing count in the sampling test cannot
/// be defeated inside this type without first giving it one. The program it
/// records ([`Self::spawned_program`]) is not that: it is the same `git` for
/// all four commands, so it tells none of them from another.
///
/// **Its kill reaches every process git starts, on each platform.** On Unix
/// the child leads a process group of its own, which the kill ends whole
/// (`fixture::kill_process_group`) and the wait awaits empty
/// (`fixture::await_group_end`). On Windows it runs in a private job of its
/// own (`agent::proc::ChildInJob`): created suspended and assigned to the job
/// before its first instruction runs, so every process it starts is in the
/// job; the kill terminates the job and the wait awaits it empty. There the
/// kill was `Child::kill` until this, which ends the direct child alone,
/// while `git worktree add`'s `reset --hard` and the children of the other
/// commands ran on. The job is closed, with
/// `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, when this drops.
///
/// [`Child::kill`]: std::process::Child::kill
struct SampledChild {
    /// The child. On Unix the leader of a process group of its own
    /// ([`Self::command`]); on Windows in a private job of its own, which
    /// derefs to the [`std::process::Child`] ([`Self::spawn_command`]).
    #[cfg(not(windows))]
    child: std::process::Child,
    #[cfg(windows)]
    child: crate::agent::proc::ChildInJob,
    /// Started once [`Command::spawn`] has returned, so what [`Self::kill`]
    /// reads off it is time the child was left *running* rather than the
    /// cost of starting it — and so an unwaited kill reads as the ~0 it is.
    spawned: std::time::Instant,
    /// The program the [`Command`] whose `spawn()` returned [`Self::child`]
    /// ran, read off that very `Command` with [`Command::get_program`]: the
    /// program only, never its arguments. Written only by [`Self::spawn`].
    spawned_program: PathBuf,
    /// What the clock said when a kill fired at this child, or `None` if
    /// none ever did. Written only by [`Self::kill`].
    fired: Option<std::time::Duration>,
    /// How long after the child's reap every process it started was gone —
    /// its process group on Unix, its job on Windows — or `None` until
    /// [`Self::wait`] has run.
    group_ended: Option<std::time::Duration>,
}

impl SampledChild {
    /// The program the sampler runs: [`super::fixture::sampled_git`]'s
    /// `git`, as `fixture::KillableGitChild`'s is. On Windows that is the
    /// real `<MinGW prefix>\bin\git.exe` (`mingw64`, or `ucrt64` on newer
    /// images) rather than Git for Windows' `cmd\git.exe` launcher, whose
    /// kill would leave the real git running
    /// (`PR249-KILL-SAMPLER-WINDOWS-WRAPPER`); `git` by name everywhere else.
    ///
    /// It fails closed, on [`may_sample_as_git`]: on Windows this panics
    /// unless the program is the real git. `sampled_git` falls back to `git`
    /// when `git --exec-path` does not lead to the real binary, and that `git`
    /// is the launcher; an inherited `GIT_EXEC_PATH=<root>\libexec\git-core`
    /// leads it to `<root>\bin\git.exe`, which is a launcher too.
    ///
    /// What the tests cannot show is stated here. Off Windows, `program()` is
    /// `git` by name. A spawn that ran `git` by name instead would look the
    /// same there, so only a Windows run can catch that edit. Where git
    /// resolves, nothing shows that `program()` consults the decision. Where
    /// it does not resolve, both Windows-side tests fail on the same
    /// predicate. A real git outside the four MinGW prefixes is refused.
    fn program() -> &'static Path {
        let program = super::fixture::sampled_git();
        assert!(
            may_sample_as_git(program, cfg!(windows)),
            "the census kill sampler needs Git for Windows' real <MinGW prefix>\\bin\\git.exe \
             (mingw64, ucrt64, clangarm64 or mingw32), and `fixture::sampled_git` resolved {program:?}: \
             killing a launcher would leave the real git running (PR249-KILL-SAMPLER-WINDOWS-WRAPPER)"
        );
        program
    }

    /// The command [`Self::spawn`] starts: `program -C cwd -c
    /// core.fsmonitor=false <args>`, its streams discarded, in a process
    /// group of its own on Unix (on Windows the job is
    /// [`Self::spawn_command`]'s). Taking `program` as an argument lets a
    /// test show that what runs is the program given, on every platform.
    fn command(program: &Path, cwd: &Path, args: &[String]) -> Command {
        let mut command = Command::new(program);
        command
            .arg("-C")
            .arg(cwd)
            .args(["-c", "core.fsmonitor=false"])
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt as _;
            command.process_group(0);
        }
        command
    }

    /// Spawn the child in a process group of its own on Unix and in a
    /// private job of its own on Windows, so that [`Self::kill`] reaches the
    /// children git starts — `git worktree add`'s `reset --hard` — and not
    /// the leader alone. Until PR10's round 5 this sampler killed the leader
    /// alone on Unix (round 2's group kill reached
    /// `fixture::KillableGitChild`, the other samplers' child), and CI's
    /// macOS leg at `869e336a` met that child still populating the checkout
    /// — `PR136`'s first fingerprint — at the forced removal. On Windows it
    /// killed the leader alone until the job.
    fn spawn(cwd: &Path, args: &[String]) -> Self {
        Self::spawn_command(Self::command(Self::program(), cwd, args))
    }

    /// Spawn `command` as the sampled child: as it is on Unix, where
    /// [`Self::command`] gave it a process group of its own; on Windows
    /// suspended, assigned to a new private job before its first instruction
    /// runs and only then resumed (`agent::proc::ChildInJob::spawn`), so that
    /// every process it starts is in the job. Apart from [`Self::spawn`] so
    /// that a test can hand it a command whose streams it changed.
    fn spawn_command(mut command: Command) -> Self {
        // Read off the `Command` that spawns the child, before the spawn, so
        // the clock read below stays the first thing after it.
        let spawned_program = PathBuf::from(command.get_program());
        #[cfg(not(windows))]
        let child = command.spawn().expect("spawn the sampled git child");
        #[cfg(windows)]
        let child = crate::agent::proc::ChildInJob::spawn(&mut command)
            .expect("spawn the sampled git child in a private job");
        Self {
            child,
            spawned: std::time::Instant::now(),
            spawned_program,
            fired: None,
            group_ended: None,
        }
    }

    /// Kill the child and every process it started, recording when the kill
    /// fired. On Unix that is `SIGKILL` to its process group
    /// (`fixture::kill_process_group`). On Windows it is `TerminateJobObject`
    /// on its job, with exit code 1 for every process in it, the code
    /// `Child::kill` gives too and the one `fixture::died_by_kill` reads as a
    /// kill there. Neither waits: [`Self::wait`] does.
    ///
    /// The clock is read at the instant of the kill and stored *after* the
    /// kill has returned. Read at that instant, the value is the kill's
    /// actual timing rather than the timing it was asked for; stored after
    /// the call, the record cannot outlive the call's removal, because
    /// deleting the call that kills leaves `outcome` unbound and the module
    /// stops compiling. The kill's own answer is returned and recorded by the
    /// caller; nothing here decides what it means.
    ///
    /// What that still leaves reachable is a fake that keeps the call and
    /// throws its effect away. The kill floor at the end of the sampling
    /// test is what covers that: it is over wait statuses, which nothing
    /// but a real kill produces.
    fn kill(&mut self) -> std::io::Result<()> {
        let fired = self.spawned.elapsed();
        #[cfg(not(windows))]
        let outcome = super::fixture::kill_process_group(&mut self.child);
        #[cfg(windows)]
        let outcome = self.child.terminate();
        self.fired = Some(fired);
        outcome
    }

    /// Reap the child, then wait until every process it started is gone,
    /// bounded by `fixture::GROUP_END_BOUND`, and record how long that took
    /// in [`Self::group_ended`]: the proof `recover_sample` runs under is
    /// that no writer the child started is alive, and the child's reap alone
    /// is not that proof. On Unix that is its whole process group
    /// (`fixture::await_group_end`); on Windows its job, polled until the
    /// job's active process count is 0 (`Self::await_job_end`). Past the
    /// bound it panics, in the same words on both.
    fn wait(&mut self) -> std::io::Result<std::process::ExitStatus> {
        let status = self.child.wait()?;
        #[cfg(not(windows))]
        let ended = super::fixture::await_group_end(self.pgid());
        #[cfg(windows)]
        let ended = self.await_job_end();
        self.group_ended = Some(ended.unwrap_or_else(|outlived| {
            panic!("the sampled git child's group outlived its leader: {outlived}")
        }));
        Ok(status)
    }

    /// How long after the child's reap its job had no active process, polled
    /// once a millisecond as `fixture::await_group_end` polls a group, or
    /// what the job still held when `fixture::GROUP_END_BOUND` ran out. An
    /// accounting query that fails is answered at once, and never as an
    /// empty job.
    #[cfg(windows)]
    fn await_job_end(&self) -> Result<std::time::Duration, String> {
        let started = std::time::Instant::now();
        let pid = self.child.id();
        loop {
            let active = self.child.active_processes().map_err(|error| {
                format!(
                    "the job of pid {pid} could not be counted {:?} after its leader was \
                     reaped: {error}",
                    started.elapsed()
                )
            })?;
            if active == 0 {
                return Ok(started.elapsed());
            }
            let waited = started.elapsed();
            if waited >= super::fixture::GROUP_END_BOUND {
                return Err(format!(
                    "the job of pid {pid} still had {active} active processes {waited:?} after \
                     its leader was reaped (the bound is {:?})",
                    super::fixture::GROUP_END_BOUND
                ));
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    /// The child's pid, which on Unix is also its process group's id:
    /// [`Self::command`] makes it the leader of a group of its own. On
    /// Windows it is the pid alone, which the report names beside the job.
    fn pgid(&self) -> i32 {
        i32::try_from(self.child.id()).expect("a pid fits in i32")
    }
}

/// [`head_reflog`] reads a reflog whose path holds a byte no UTF-8 spells:
/// it keeps `git rev-parse --git-path logs/HEAD`'s answer as bytes and
/// decodes it with `parsers::decode_path`, so the report holds the reflog's
/// bytes where reading the answer as UTF-8 said "not UTF-8" and lost them
/// (§8: a path is never assumed to be UTF-8).
///
/// The worktree asked is a linked one at an ASCII path, not the byte-named
/// repository's main worktree: there Git answers the relative
/// `.git/logs/HEAD`, which reaches the file with no byte of the name in it,
/// while a linked worktree's answer is the absolute path of its reflog inside
/// the byte-named repository's `.git/worktrees/<name>/`. Unix, where such a
/// path exists at all, and skipped where the filesystem refuses the name
/// with `EILSEQ`, as
/// `an_absent_add_target_in_a_byte_named_repository_still_classifies` is.
#[cfg(unix)]
#[test]
fn the_report_reads_a_reflog_whose_path_is_not_utf8() {
    use std::os::unix::ffi::OsStringExt as _;
    let tree = scratch("byte-named-reflog");
    let root = tree.path();
    let repo = root.join(std::ffi::OsString::from_vec(b"repo-\xff".to_vec()));
    match fs::create_dir_all(&repo) {
        Ok(()) => {}
        Err(error) if error.raw_os_error() == Some(libc::EILSEQ) => {
            eprintln!(
                "skipped: this filesystem refuses a directory name that is not UTF-8 — {error} \
                 (errno {:?}, EILSEQ) — so the byte-named repository whose reflog is read cannot \
                 exist here, and neither can the path this test reads it by",
                error.raw_os_error()
            );
            return;
        }
        Err(error) => panic!("a repository directory Git can name and UTF-8 cannot: {error}"),
    }
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["config", "user.email", "tests@upstroke.local"],
        &["config", "user.name", "upstroke tests"],
    ] {
        let output = git_out(&repo, args);
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    fs::write(repo.join("a.txt"), "one\n").expect("seed file");
    for args in [&["add", "-A"][..], &["commit", "-q", "-m", "seed"]] {
        let output = git_out(&repo, args);
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let worktree = root.join("linked");
    git_os(
        &repo,
        &[
            OsStr::new("worktree"),
            OsStr::new("add"),
            OsStr::new("-q"),
            worktree.as_os_str(),
            OsStr::new("-b"),
            OsStr::new("linked"),
        ],
    );

    // The worktree's administrative directory, the one entry Git made under
    // the repository's `.git/worktrees/`.
    let admins = fs::read_dir(repo.join(".git").join("worktrees"))
        .expect("the repository's .git/worktrees")
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<std::io::Result<Vec<_>>>()
        .expect("the entries of .git/worktrees");
    let [admin] = admins.as_slice() else {
        panic!("one linked worktree is registered: {admins:?}");
    };
    let head = git(&worktree, &["rev-parse", "HEAD"]);
    let zero = "0".repeat(40);
    // The last line is torn mid-entry, without its newline.
    let bytes = format!(
        "{zero} {head} upstroke tests <tests@upstroke.local> 1700000000 +0000\tbranch: Created \
         from HEAD\n{head} {zero} upstroke tests <tests@upstr"
    )
    .into_bytes();
    // `write_file` makes `logs/` when it is absent.
    write_file(&admin.join("logs").join("HEAD"), &bytes);

    let answered = head_reflog(&worktree);
    assert!(
        answered.contains(&format!("all {} bytes of ", bytes.len()))
            && answered.contains(&format!(": \"{}\"", bytes.escape_ascii())),
        "the reflog of a worktree whose repository's path is not UTF-8 is read, its torn last \
         line exactly as it is: {answered}"
    );
}

// -----------------------------------------------------------------------
// ST-07 for this lane: every site, both phases
// -----------------------------------------------------------------------

/// `fault_injection_registry.completeness_rule`: "every site x hook phase …
/// is observed executed at least once by the suite … an unobserved site,
/// phase, point, or mode fails".
///
/// Restricted to the four groups this lane owns, and derived from their
/// `ALL` slices, so a group that gains a variant fails this until a funnel
/// executes it.
#[test]
fn every_site_this_lane_owns_executes_both_hook_phases() {
    let fixture = Fixture::created("grand-tour");
    let (mut hooks, shared) = harness();
    let manager = &fixture.manager;
    let integration = "refs/heads/upstroke/run-1";
    let candidates = "refs/upstroke/runs/run-1/candidates/kalpha/1";
    let pin = "refs/upstroke/runs/run-1/candidate-prepared/kalpha/1";
    let prepared = "refs/upstroke/runs/run-1/prepared/1";

    // The execution root already exists (Fixture::created), so run the site
    // again: it is idempotent and this is the tour's first observation.
    manager
        .create_execution_root(&mut hooks)
        .expect("Worktree.CreateExecutionRoot");
    manager
        .create_ref_zero_old(
            &mut hooks,
            RefSite::CreateIntegration,
            integration,
            &fixture.head,
        )
        .expect("Ref.CreateIntegration");

    // A task worktree, its capture, and its snapshot.
    let task = fixture.task("alpha", 1);
    manager
        .write_intent(&mut hooks, &task)
        .expect("Worktree.WriteIntent");
    let task_path = manager
        .add_worktree(&mut hooks, &task, &fixture.head)
        .expect("Worktree.Add");
    manager
        .verify_worktree(&mut hooks, &task, &Quiescence::AtBase(fixture.head.clone()))
        .expect("Worktree.Verify")
        .expect("quiescent");
    fs::write(task_path.join("worker.txt"), "worker\n").expect("worker edit");
    manager
        .candidate_stage(&mut hooks, &task, &[])
        .expect("Object.CandidateStage");
    let tree = manager
        .candidate_write_tree(&mut hooks, &task)
        .expect("Object.CandidateWriteTree");

    let snapshot = manager
        .add_snapshot(
            &mut hooks,
            &SnapshotName::gates(0, 1, 1),
            &SnapshotInput::Tree {
                tree: oid(&tree),
                parent: oid(&fixture.head),
            },
        )
        .expect("Object.SnapshotCommitTree + Snapshot.WriteIntent + Snapshot.Add");
    manager
        .remove_snapshot(&mut hooks, &snapshot)
        .expect("Snapshot.Remove + Snapshot.RemoveIntent");

    let candidate = manager
        .candidate_commit_tree(&mut hooks, &tree, &fixture.head, "candidate")
        .expect("Object.CandidateCommitTree");
    manager
        .create_ref_zero_old(&mut hooks, RefSite::PinCandidatePrepared, pin, &candidate)
        .expect("Ref.PinCandidatePrepared");
    manager
        .create_ref_zero_old(
            &mut hooks,
            RefSite::CreateCandidates,
            candidates,
            &candidate,
        )
        .expect("Ref.CreateCandidates");
    manager
        .delete_ref_expected_old(&mut hooks, RefSite::DeleteCandidatePin, pin, &candidate)
        .expect("Ref.DeleteCandidatePin");
    manager
        .remove_worktree(&mut hooks, &task)
        .expect("Worktree.Remove");
    manager
        .remove_intent(&mut hooks, &task)
        .expect("Worktree.RemoveIntent");

    // A repair worktree, for the last Object site.
    let repair = fixture.task("repair", 1);
    manager.write_intent(&mut hooks, &repair).expect("intent");
    manager
        .add_worktree(&mut hooks, &repair, &fixture.head)
        .expect("worktree");
    manager
        .repair_materialize(&mut hooks, &repair, &fixture.side)
        .expect("Object.RepairMaterialize");
    manager
        .remove_worktree(&mut hooks, &repair)
        .expect("remove");
    manager.remove_intent(&mut hooks, &repair).expect("intent");

    // The stale integration transaction: staging, cherry-pick, pin, CAS.
    let staging = Slot::Staging { sequence: 1 };
    manager
        .write_intent(&mut hooks, &staging)
        .expect("Worktree.WriteStagingIntent");
    manager
        .add_worktree(&mut hooks, &staging, &fixture.head)
        .expect("Worktree.AddStaging");
    let proposal = manager
        .proposal_cherry_pick(&mut hooks, &staging, &fixture.side)
        .expect("Object.ProposalCherryPick");
    manager
        .create_ref_zero_old(&mut hooks, RefSite::PinPrepared, prepared, &proposal)
        .expect("Ref.PinPrepared");
    manager
        .compare_and_swap_ref(
            &mut hooks,
            RefSite::CompareAndSwapIntegration,
            integration,
            &fixture.head,
            &proposal,
        )
        .expect("Ref.CompareAndSwapIntegration");
    manager
        .delete_ref_expected_old(&mut hooks, RefSite::DeletePreparedPin, prepared, &proposal)
        .expect("Ref.DeletePreparedPin");
    manager
        .remove_worktree(&mut hooks, &staging)
        .expect("Worktree.RemoveStaging");
    manager
        .remove_intent(&mut hooks, &staging)
        .expect("Worktree.RemoveStagingIntent");

    // The exact-base fast sequence: it creates no staging worktree,
    // cherry-picks nothing, and takes no prepared pin. The absence is
    // proved *inside* a sequence that demonstrably happened.
    shared
        .lock()
        .expect("harness")
        .begin_fast_sequence("exact-base-fast");
    let fast_task = fixture.task("fast", 1);
    manager
        .write_intent(&mut hooks, &fast_task)
        .expect("intent");
    let fast_path = manager
        .add_worktree(&mut hooks, &fast_task, &proposal)
        .expect("worktree");
    fs::write(fast_path.join("fast.txt"), "fast\n").expect("edit");
    manager
        .candidate_stage(&mut hooks, &fast_task, &[])
        .expect("stage");
    let fast_tree = manager
        .candidate_write_tree(&mut hooks, &fast_task)
        .expect("write-tree");
    let fast_commit = manager
        .candidate_commit_tree(&mut hooks, &fast_tree, &proposal, "fast candidate")
        .expect("commit-tree");
    manager
        .compare_and_swap_ref(
            &mut hooks,
            RefSite::CompareAndSwapIntegration,
            integration,
            &proposal,
            &fast_commit,
        )
        .expect("the fast publication is a CAS of the candidate commit itself");
    manager
        .remove_worktree(&mut hooks, &fast_task)
        .expect("remove");
    manager
        .remove_intent(&mut hooks, &fast_task)
        .expect("intent");
    shared.lock().expect("harness").end_fast_sequence();

    manager
        .delete_ref_expected_old(
            &mut hooks,
            RefSite::DeleteCandidatesRef,
            candidates,
            &candidate,
        )
        .expect("Ref.DeleteCandidatesRef");
    manager
        .remove_execution_root(&mut hooks, RootRemoval::AtFinalization)
        .expect("Worktree.RemoveExecutionRoot");

    // The bijection, over the enums rather than over a list.
    let harness = shared.lock().expect("harness");
    let sites = lane_sites();
    assert_eq!(
        sites.len(),
        WorktreeSite::ALL.len()
            + SnapshotSite::ALL.len()
            + RefSite::ALL.len()
            + ObjectSite::ALL.len(),
        "the lane's site count comes from the frozen enums"
    );
    assert_eq!(sites.len(), 29, "eleven + four + eight + six");
    let mut missing: Vec<String> = Vec::new();
    for site in &sites {
        for phase in HookPhase::PHASES {
            if !harness.observed(*site, *phase) {
                missing.push(format!("{site} {phase}"));
            }
        }
    }
    assert!(
        missing.is_empty(),
        "every site of this lane executes both hook phases; unobserved: {missing:?}"
    );

    // The no-execution record, per sequence and not per process.
    let sequence = harness
        .fast_sequence("exact-base-fast")
        .expect("the suite exercised a fast sequence");
    for absent in [
        EffectSiteId::Worktree(WorktreeSite::AddStaging),
        EffectSiteId::Object(ObjectSite::ProposalCherryPick),
        EffectSiteId::Ref(RefSite::PinPrepared),
    ] {
        assert!(
            !sequence.ran(absent),
            "`{absent}` must not execute for a fast sequence"
        );
    }
    assert!(
        !sequence.touched().is_empty(),
        "and the absence has to be proved inside a sequence that really ran"
    );
    assert!(
        harness.touched(EffectSiteId::Object(ObjectSite::ProposalCherryPick)),
        "…while the suite as a whole did exercise the stale path, so the absence is a \
             statement about the trace and not about the process"
    );
}

/// Make the index stat-dirty and nothing else: one tracked file's timestamp
/// moves to `seconds` after the epoch while its content stays byte for byte
/// what the index records.
///
/// This is the whole input. A refresh is then the only thing that would write
/// the index, so an index whose bytes move across the call under test moved
/// because that call refreshed it.
///
/// **Into the past, and a different second per call.** Git will not cache a
/// stat that is not older than the index it is writing — the racily-clean
/// rule, at one-second granularity where the build has no nanosecond support —
/// so a file rewritten *now* leaves a refresh with nothing it is allowed to
/// write back, and the measurement reads clean for a reason that has nothing to
/// do with the repair. Measured on git 2.43 in a linked worktree: rewriting the
/// file byte for byte moved no index at all, the same file aged to 2001 moved
/// it, and aging it twice to the same second moved it only once.
fn age_tracked_file(path: &Path, seconds: u64) {
    let file = path.join("a.txt");
    let handle = fs::OpenOptions::new()
        .write(true)
        .open(&file)
        .expect("open a tracked file the fixture seeded");
    handle
        .set_times(
            fs::FileTimes::new()
                .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds)),
        )
        .expect("age the file the index recorded a stat for");
}

/// [`temporary_object_files`] answers for the thirteen names planted below
/// as `git prune -n` answers for them — the same `git prune -n` is read after
/// each planting, so the table is Git's and not this test's.
///
/// `resource_accounting[R27]` says "Git prunes temporary object files itself",
/// so `git prune` is the authority on which files these are. Measured on
/// git 2.43.0 by planting one candidate name in each plausible place and
/// reading `git prune -n`
/// (`~/tactus-artifacts/tmpobj-evidence/03-git-prune-own-set.log`,
/// `21-r5-git-prune-producers-outside-the-sample.log`): every row below
/// marked `true` was named "Removing stale temporary file" — or "directory",
/// for the one directory — and the rows marked `false` were not:
/// `objects/ab/tmp_other_fanout` is reported as a *bad sha1 file* and counted
/// in `garbage`, `objects/info/tmp_info` is left alone, and `repack`'s
/// `.tmp-<pid>-pack-*` is not named. The
/// same `git prune -n` is run here after each planting: a row the predicate
/// and this git disagree on fails, so for the thirteen names planted below
/// the table is this git's and not this test's
/// (`PR258-PRUNE-SET-IS-A-SELF-ORACLE`). That is the whole of what the
/// cross-check establishes. It plants fixed names and discovers none from a
/// producer, so a git that adopts a new temporary spelling while `prune`
/// keeps naming the old ones passes every row here with the scan blind to
/// the new name (`PR258-PRUNE-ORACLE-FUTURE-COVERAGE-OVERSTATED`).
///
/// The fan-out rows are the ones that were missed. A loose object's
/// temporary file is written in the fan-out directory the object's final
/// name will live in by `hash-object -w` and `write-tree`
/// (`02-strace-where-git-writes.log`), so a scan of the root and `pack`
/// alone never saw the file a killed write leaves: a real `SIGKILL`
/// requested at half of a separately measured 3.878 s write left
/// `objects/b7/tmp_obj_ybqfZf` and this function answered `false`
/// (`G4-TEMP-OBJECT-FANOUT-UNSCANNED`, `01-real-kill-frozen.log`). The root
/// rows are real too: a streamed object above `core.bigFileThreshold` is
/// written at the root, its fan-out unknown until the stream ends
/// (`20-r5-strace-git-writes-in-three-places.log`). `00` and `ff` are the
/// two ends of the range the scan probes, and a range short by one at either
/// end answers `false` for exactly one of them
/// (`PR258-FANOUT-RANGE-BOUNDS-UNWITNESSED`).
///
/// Each name is planted **alone** and removed again, so each row is this
/// function's answer to that name and nothing else.
#[test]
fn temporary_object_files_answers_for_the_files_git_prunes_as_its_own() {
    let fixture = Fixture::new("temp-object-scan");
    let objects = object_directory(&fixture.base).expect("object directory");
    // `pack` and `info` are created empty by `git init` itself (git 2.43.0,
    // `32-r6-git-init-directories.log`). The planting places are made to
    // exist here whatever the fixture's history, and `create_dir_all` is a
    // no-op for the ones already there.
    for directory in ["pack", "info", "00", "ab", "ff"] {
        fs::create_dir_all(objects.join(directory)).expect("a store directory");
    }

    assert!(
        !temporary_object_files(&fixture.base).expect("scan"),
        "a store Git has not been killed inside holds none"
    );
    assert_eq!(
        prune_names(&fixture.base),
        Vec::<String>::new(),
        "and this git's `prune -n` names no stale temporary in it"
    );

    for (relative, planted_as, git_calls_it_its_own) in [
        // The object root: any `tmp_` name ...
        ("tmp_obj_root", Planted::File, true),
        ("tmp_other_root", Planted::File, true),
        // ... including receive-pack's quarantine directory, which is there
        // for the length of a push into the repository and which prune
        // removes as "a stale temporary directory".
        ("tmp_objdir-incoming-AbCdEf", Planted::Directory, true),
        // The pack directory: any `tmp_` name, which is the pack Git was
        // writing, the index it writes beside it, and the reverse index.
        ("pack/tmp_pack_p", Planted::File, true),
        ("pack/tmp_idx_p", Planted::File, true),
        ("pack/tmp_rev_p", Planted::File, true),
        // A fan-out directory: `tmp_obj_` is Git's temporary loose object —
        // at both ends of the range the scan probes, and in the middle.
        ("00/tmp_obj_first", Planted::File, true),
        ("ab/tmp_obj_fanout", Planted::File, true),
        ("ff/tmp_obj_last", Planted::File, true),
        // A fan-out name that is not `tmp_obj_`: `git prune -n` reported the
        // planted `ab/tmp_other_fanout` as a bad sha1 file, counted in
        // `garbage`, and did not name it, so it is not this element.
        ("ab/tmp_other_fanout", Planted::File, false),
        // `git prune -n` left the planted `info/tmp_info` alone.
        ("info/tmp_info", Planted::File, false),
        // `repack` names its in-flight pack `.tmp-<pid>-pack-*`; `git prune -n`
        // did not name the two planted here, so R27's "Git prunes temporary
        // object files itself" does not cover them and neither does this.
        (".tmp-1-pack-x.pack", Planted::File, false),
        ("pack/.tmp-1-pack-y.pack", Planted::File, false),
    ] {
        let planted = objects.join(relative);
        match planted_as {
            Planted::File => fs::write(&planted, b"half an object\n").expect("plant"),
            Planted::Directory => {
                fs::create_dir(&planted).expect("plant");
                fs::write(planted.join("held"), b"an object in quarantine\n").expect("plant");
            }
        }
        assert_eq!(
            temporary_object_files(&fixture.base).expect("scan"),
            git_calls_it_its_own,
            "{relative}: `git prune` {} call it a stale temporary",
            if git_calls_it_its_own {
                "does"
            } else {
                "does not"
            }
        );
        let named = prune_names(&fixture.base);
        assert_eq!(
            named
                .iter()
                .any(|name| name.ends_with(&format!("objects/{relative}"))),
            git_calls_it_its_own,
            "{relative}: this git's own `prune -n` {} name it, and the table says it {}: {named:?}",
            if git_calls_it_its_own {
                "does not"
            } else {
                "does"
            },
            if git_calls_it_its_own {
                "does"
            } else {
                "does not"
            }
        );
        match planted_as {
            Planted::File => fs::remove_file(&planted).expect("unplant"),
            Planted::Directory => fs::remove_dir_all(&planted).expect("unplant"),
        }
        assert!(
            !temporary_object_files(&fixture.base).expect("scan"),
            "{relative}: and removing it leaves the store with none"
        );
    }
}

/// The scan reads a store's real shape without walking what is not a fan-out.
///
/// A loose object's own name is 38 hexadecimal characters in a two-character
/// directory, and neither is a temporary file; `pack` holds packs and their
/// indexes; `info` holds `alternates` and `packs`. None of them is an answer.
/// The scan resolves Git's 256 canonical two-digit names by construction, so
/// `objects/abc` is never a candidate against the shipped design; the decoy
/// assertion below cannot fail against it and is kept as the guard against a
/// revert to name filtering with a loose prefix match
/// (`PR258-DECOY-DOC-OVERSTATES-ITS-GUARD`). A regular file at a two-digit
/// name resolves but is not a directory, so it is not a fan-out and is not
/// read as one — without that guard `read_dir` on it would be an inspection
/// error, `NotADirectory`, for a store nothing is wrong with
/// (`PR258-IS-DIR-GUARD-UNWITNESSED`).
#[test]
fn the_temporary_object_scan_answers_no_for_a_store_of_ordinary_objects() {
    let fixture = Fixture::new("temp-object-scan-negative");
    let objects = object_directory(&fixture.base).expect("object directory");
    assert!(
        !temporary_object_files(&fixture.base).expect("scan"),
        "the fixture's own objects are not temporary files"
    );

    // A directory that begins with two hex digits but is not a fan-out, and a
    // `tmp_obj_` name inside it: not Git's, not descended into.
    let decoy = objects.join("abc");
    fs::create_dir_all(&decoy).expect("a decoy directory");
    fs::write(decoy.join("tmp_obj_decoy"), b"not in a fan-out\n").expect("plant");
    assert!(
        !temporary_object_files(&fixture.base).expect("scan"),
        "`objects/abc` is not a fan-out directory, so nothing in it is one of Git's"
    );

    // And a fan-out directory that holds only real loose objects.
    let fan_out = objects.join("cd");
    fs::create_dir_all(&fan_out).expect("a fan-out directory");
    fs::write(
        fan_out.join("ef0123456789abcdef0123456789abcdef0123"),
        b"a loose object's name is not a temporary file\n",
    )
    .expect("plant");
    assert!(
        !temporary_object_files(&fixture.base).expect("scan"),
        "a fan-out holding only objects holds no temporary object file"
    );

    // And a regular file at a fan-out name: resolved, not a directory, not
    // read.
    let (file_at_a_fan_out_name, _) = unused_alphabetic_fan_out_pair(&objects);
    fs::write(
        &file_at_a_fan_out_name,
        b"a file where a fan-out could be\n",
    )
    .expect("plant");
    assert!(
        !temporary_object_files(&fixture.base)
            .expect("a regular file at a fan-out name is not an inspection failure"),
        "a regular file at a two-digit name is not a fan-out"
    );
}

/// Every platform constructs the upper-case witness and asserts the scan
/// against its native lookup result. An occupied `ab` cannot suppress it.
/// Unix additionally supplies a lower-case symlink alias when the filesystem
/// distinguishes the spellings, so ordinary case-sensitive CI also executes
/// positive alias detection.
///
/// **Which branch guards what.** The native branch — Git's lower-case path
/// resolving to the stored upper-case fan-out — is the one that guards
/// `PR258-CASEFOLD-FANOUT-INVISIBLE`, and it is *required* only where the
/// leg declares it: `ci.yml` sets `TEMP_FOLDS_CASE` to `1` on the
/// `macos-latest` test step and on the suite step of `test-windows-hosted`,
/// whose temporary directories fold case, so a green there records that this
/// branch ran (both legs passed the round-5 assertion of that branch at
/// `f4a351be`, where the Windows leg was the `winguest` step of the
/// self-hosted guest, retired on 2026-11-20).
/// Anywhere the variable is not `1` the branch is observed, not required:
/// on a case-sensitive volume — the ubuntu leg, the build box the nine gates
/// run on, a developer whose `TMPDIR` is a case-sensitive APFS volume — the
/// native assertion is `false == false`, which any implementation that
/// answers `false` there satisfies, the round-2 name filter included, and
/// the symlink half then guards the link-following repair and nothing about
/// case. Round 5 keyed the requirement on the target OS instead,
/// `cfg!(any(target_os = "macos", windows))`, which fails this test on a
/// supported case-sensitive volume before the scan is checked; the round-5
/// regression lens executed the equivalent `cfg!(unix)` branch on Linux
/// (`PR258-CASEFOLD-EXPECTATION-KEYED-ON-TARGET-OS`). So the casefold P1 is
/// guarded by a gate on the legs that declare the variable -- macOS, and
/// `test-windows-hosted` -- and by no gate on the ubuntu leg or on
/// this box
/// (`PR258-CASEFOLD-GUARD-PLATFORM-SHAPED`).
#[test]
fn the_temporary_object_scan_resolves_case_aliases_as_the_filesystem_does() {
    let fixture = Fixture::new("temp-object-case-alias");
    let objects = object_directory(&fixture.base).expect("object directory");
    fs::create_dir_all(objects.join("ab")).expect("an occupied ordinary fan-out");
    let (lower, upper) = unused_alphabetic_fan_out_pair(&objects);
    fs::create_dir(&upper).expect("the upper-case fan-out");
    fs::write(upper.join("tmp_obj_case_alias"), b"half an object\n").expect("plant");
    let native_alias = match fs::metadata(&lower) {
        Ok(metadata) => {
            assert!(
                metadata.is_dir(),
                "the native alias resolves to a directory"
            );
            true
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => panic!("inspect the lower-case lookup {}: {error}", lower.display()),
    };
    // Required only where the leg declares it: `ci.yml` sets
    // `UPSTROKE_TEST_TEMP_FOLDS_CASE=1` on the macOS test step and the suite
    // step of `test-windows-hosted`, and a green there records that the
    // native branch of this guard ran.
    // Everywhere else the branch is observed, so a case-sensitive volume —
    // a developer's `TMPDIR` on case-sensitive APFS — takes the negative
    // branch below instead of failing here.
    if std::env::var_os(TEMP_FOLDS_CASE).is_some_and(|value| value == "1") {
        assert!(
            native_alias,
            "{TEMP_FOLDS_CASE}=1 declares that the temporary directory {} folds case, but Git's \
             lower-case path {} did not resolve to the stored upper-case fan-out: the leg's \
             declaration and its filesystem disagree",
            std::env::temp_dir().display(),
            lower.display()
        );
    }
    assert_eq!(
        temporary_object_files(&fixture.base).expect("scan stored upper-case fan-out"),
        native_alias,
        "Git reaches the stored upper-case directory exactly when its lower-case path resolves"
    );

    #[cfg(unix)]
    {
        if !native_alias {
            std::os::unix::fs::symlink(&upper, &lower).expect("provide the lower-case alias");
        }
        assert!(
            temporary_object_files(&fixture.base).expect("scan through the lower-case alias"),
            "the lower-case alias reaches the temporary object on every Unix test filesystem"
        );
    }

    fs::remove_file(upper.join("tmp_obj_case_alias")).expect("unplant");
    assert!(
        !temporary_object_files(&fixture.base).expect("scan after removing residue"),
        "removing the temporary object leaves neither spelling with residue"
    );
}

/// Execute with TMPDIR (Unix) or the system temporary directory (Windows) on a
/// case-insensitive filesystem. This fails its prerequisite instead of silently
/// passing on a case-sensitive volume. It never runs in CI — nothing passes
/// `--ignored` — and on a case-sensitive volume the default alias test above
/// takes its negative branch, which a `read_dir` filter that discards stored
/// upper-case names before resolving Git's lower-case path also satisfies; so
/// this witness is what rejects that filter on Linux, and it was executed on
/// ext4 casefold (`09-r3-targeted.log`, `13-r3-mutations-M9-native-casefold.log`)
/// rather than by a gate.
#[test]
#[ignore = "requires a case-insensitive temporary filesystem; run explicitly with --ignored"]
fn a_native_case_insensitive_fan_out_alias_is_detected() {
    let fixture = Fixture::new("temp-object-native-case-alias");
    let objects = object_directory(&fixture.base).expect("object directory");
    let (lower, upper) = unused_alphabetic_fan_out_pair(&objects);
    fs::create_dir(&upper).expect("the stored upper-case fan-out");
    assert!(
        fs::metadata(&lower)
            .expect("this integration test requires native case-insensitive path lookup")
            .is_dir(),
        "Git's lower-case path resolves to the stored upper-case directory"
    );
    assert!(
        !temporary_object_files(&fixture.base).expect("scan the empty alias"),
        "an empty alias is not temporary residue"
    );
    fs::write(upper.join("tmp_obj_native_alias"), b"half an object\n").expect("plant");
    assert!(
        temporary_object_files(&fixture.base).expect("scan the native case alias"),
        "a temporary object reachable through Git's canonical path must be detected"
    );
    fs::remove_file(upper.join("tmp_obj_native_alias")).expect("unplant");
    assert!(
        !temporary_object_files(&fixture.base).expect("scan after removing residue"),
        "removing the temporary object leaves the native alias empty"
    );
}

/// A symlinked fan-out directory is one Git writes into and prunes from, so
/// the scan follows it.
///
/// `DirEntry::file_type` reports the **link**, not its target, so a scan that
/// read it walked straight past `objects/93 -> elsewhere` and answered `false`
/// for a file Git had just left inside. Found by #258's class review with a
/// real `SIGKILL` inside a `hash-object -w`: the kill left
/// `objects/93/tmp_obj_HuHQtZ`, `git prune -n` named it a stale temporary
/// file, `unreachable_objects` was empty, and the classifier answered `None`
/// with no element observed — this scan's original defect surviving its own
/// repair. [`fan_out_directories`] resolves the target with `fs::metadata`.
///
/// Unix only, because creating a directory symlink on Windows needs a
/// privilege the CI runner does not hold. The resolution itself is
/// `fs::metadata` on every platform.
#[cfg(unix)]
#[test]
fn a_symlinked_fan_out_directory_is_followed_as_git_follows_it() {
    let fixture = Fixture::new("temp-object-symlink");
    let objects = object_directory(&fixture.base).expect("object directory");
    let elsewhere = fixture.root.join("fan-out-elsewhere");
    fs::create_dir_all(&elsewhere).expect("the directory the fan-out points at");
    let (fan_out, _) = unused_alphabetic_fan_out_pair(&objects);
    std::os::unix::fs::symlink(&elsewhere, &fan_out).expect("the unused fan-out symlink");

    assert!(
        !temporary_object_files(&fixture.base).expect("scan"),
        "a symlinked fan-out holding nothing holds no temporary object file"
    );

    fs::write(elsewhere.join("tmp_obj_HuHQtZ"), b"half an object\n").expect("plant");
    assert!(
        temporary_object_files(&fixture.base).expect("scan"),
        "Git writes tmp_obj_* through the fan-out link and prunes it through the link, \
         so the scan reads through the link"
    );

    fs::remove_file(elsewhere.join("tmp_obj_HuHQtZ")).expect("unplant");
    assert!(
        !temporary_object_files(&fixture.base).expect("scan"),
        "and removing it leaves the store with none"
    );

    // A dangling link is a name that is gone, which holds nothing and is not
    // an inspection failure.
    fs::remove_dir_all(&elsewhere).expect("drop the target");
    assert!(
        !temporary_object_files(&fixture.base).expect("a dangling fan-out link is not an error"),
        "a fan-out link with no target holds no temporary object file"
    );
}

/// An inspection failure at a later canonical name cannot discard an answer an
/// earlier fan-out already gave; once nothing earlier answers, the failure is
/// the caller's to see rather than a silent `false`.
///
/// Round 4's `fan_out_directories` collected all 256 probes before the caller
/// read any, so a symlink loop at a later name turned a store whose
/// `objects/00` held residue from `Ok(true)` into `Err(FilesystemLoop)`
/// (`PR258-EAGER-FANOUT-PROBE-DISCARDS-A-KNOWN-TRUE`); the probe is streamed
/// into the read now. The loop is also the witness for the `fs::metadata`
/// error arm: replaced by a skip, the scan reads `Ok(false)` for a store it
/// could not inspect (`PR258-ERROR-ARMS-SILENCEABLE`).
///
/// Unix only, because the loop is a symlink.
#[cfg(unix)]
#[test]
fn a_fan_out_link_that_loops_is_an_inspection_error_once_no_earlier_fan_out_answers() {
    let fixture = Fixture::new("temp-object-symlink-loop");
    let objects = object_directory(&fixture.base).expect("object directory");
    let first = objects.join("00");
    fs::create_dir_all(&first).expect("the first fan-out the scan probes");
    fs::write(first.join("tmp_obj_early"), b"half an object\n").expect("plant");
    // Every alphabetic pair sorts after `00`, so the loop is probed later.
    let (looped, _) = unused_alphabetic_fan_out_pair(&objects);
    std::os::unix::fs::symlink(&looped, &looped).expect("a fan-out link that resolves to itself");
    // `ELOOP`, whose `ErrorKind` (`FilesystemLoop`) is not yet stable to name
    // and whose number differs between Linux and Darwin; the scan's error is
    // compared with the one the filesystem gives here.
    let loop_errno = match fs::metadata(&looped) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            error.raw_os_error().expect("an error the OS reported")
        }
        other => panic!("premise: resolving the link is a loop, not an absence: {other:?}"),
    };

    assert!(
        temporary_object_files(&fixture.base).expect("the answer `00` gave stands"),
        "`00` answers before the loop is probed, and its answer is not discarded"
    );

    fs::remove_file(first.join("tmp_obj_early")).expect("unplant");
    let error = temporary_object_files(&fixture.base)
        .expect_err("a fan-out that cannot be resolved is not a fan-out that holds nothing");
    assert!(
        matches!(
            &error,
            UpstrokeError::Io { path, source }
                if path == &looped && source.raw_os_error() == Some(loop_errno)
        ),
        "the error names the looping fan-out, with the OS's own errno: {error}"
    );
}

/// A fan-out this process cannot read is an inspection failure the caller
/// sees, not an absence: `PermissionDenied` is not `NotFound` (§7).
///
/// This is the one production difference the change discloses — an
/// unreadable two-digit directory makes `verify_object` return `Io` where the
/// old scan reached `Refusal::ObjectMissing` — and the `read_dir` arm that
/// carries it was replaceable by `Ok(false)` with every test green
/// (`PR258-ERROR-ARMS-SILENCEABLE`). Evaluated on the Unix legs, where a mode
/// bit binds a non-root user.
#[cfg(unix)]
#[test]
fn a_fan_out_this_process_cannot_read_is_an_inspection_error_not_an_absence() {
    use std::os::unix::fs::PermissionsExt as _;
    let fixture = Fixture::new("temp-object-unreadable-fan-out");
    let objects = object_directory(&fixture.base).expect("object directory");
    let (fan_out, _) = unused_alphabetic_fan_out_pair(&objects);
    fs::create_dir(&fan_out).expect("the fan-out");
    fs::write(fan_out.join("tmp_obj_hidden"), b"half an object\n").expect("plant");
    let _restore = RestoreMode {
        path: fan_out.clone(),
    };
    fs::set_permissions(&fan_out, fs::Permissions::from_mode(0o000)).expect("make it unreadable");
    // The injection must bite: root, or a process holding CAP_DAC_READ_SEARCH,
    // lists through a mode of 000, and this test would then measure nothing.
    assert!(
        fs::read_dir(&fan_out).is_err(),
        "prerequisite not met: the mode bit did not bind (running as root or with \
         CAP_DAC_READ_SEARCH); this test needs an unprivileged user"
    );

    let error = temporary_object_files(&fixture.base)
        .expect_err("a fan-out that cannot be read is not a fan-out that holds nothing");
    assert!(
        matches!(
            &error,
            UpstrokeError::Io { path, source }
                if path == &fan_out && source.kind() == std::io::ErrorKind::PermissionDenied
        ),
        "the error names the fan-out it could not read: {error}"
    );
}

// ---------------------------------------------------------------------------
// #329: the tolerant registry access
// (`48f2af7a:reviews/2026-10-01-pr11-follow-up-b-record.md`, §5 to §8 and its
// implementation section). The T-numbers are the record's.
// ---------------------------------------------------------------------------

/// A foreign registration half written, as the design-recast lens of design
/// review round 3 built it (FUB-D3-TORNOK): `gitdir` written, `locked` holding
/// `initializing`, `HEAD` opened and empty, no `commondir` (Git 2.43's add
/// writes `locked`, `gitdir`, the checkout's `.git`, `HEAD`, then
/// `commondir`). Git exits 0 listing it and prints a record whose `HEAD` is
/// the zero id with neither `branch` nor `detached`, which the parser refuses.
fn plant_half_written_registration(fixture: &Fixture, name: &str) -> PathBuf {
    let admin = fixture
        .manager
        .common_git_dir()
        .join("worktrees")
        .join(name);
    let checkout = fixture.root.join(format!("{name}-checkout"));
    fs::create_dir_all(&admin).expect("the foreign registration's directory");
    fs::create_dir_all(&checkout).expect("its checkout");
    fs::write(admin.join("locked"), "initializing\n").expect("its locked");
    fs::write(
        admin.join("gitdir"),
        format!("{}\n", as_git_writes_it(&checkout.join(".git"))),
    )
    .expect("its gitdir");
    fs::write(
        checkout.join(".git"),
        format!("gitdir: {}\n", as_git_writes_it(&admin)),
    )
    .expect("its checkout's .git");
    fs::write(admin.join("HEAD"), b"").expect("its HEAD, opened and not written");
    admin
}

/// What a writer that finishes the registration [`plant_half_written_registration`]
/// made writes last: `HEAD` and `commondir`, and the `locked` it unlinks.
fn finish_registration(admin: &Path, head: &str) {
    fs::write(admin.join("HEAD"), format!("{head}\n")).expect("the writer writes HEAD");
    fs::write(admin.join("commondir"), "../..\n").expect("then commondir");
    fs::remove_file(admin.join("locked")).expect("then it unlocks");
}

/// T11 (FUB-D3-TORNOK), static: a list over a registration half written that
/// nobody finishes is attempted again until its deadline and then refuses,
/// carrying the parser's refusal; never Git state.
#[test]
fn a_list_over_a_registration_half_written_refuses_at_its_deadline_and_is_never_git_state() {
    let fixture = Fixture::created("registry-tornok-static");
    let _alpha = fixture.add_task(&mut NoHooks, "alpha", 1);
    let admin = plant_half_written_registration(&fixture, "foreign-torn");
    let started = std::time::Instant::now();
    let result = fixture.manager.worktree_records();
    let took = started.elapsed();
    let message = registry_refusal(result, "a list over a half-written registration");
    assert!(took >= REGISTRY_ACCESS_DEADLINE, "{took:?}");
    assert!(
        message.contains("worktree list record"),
        "it carries the parser's refusal of the record Git printed: {message}"
    );
    fs::remove_dir_all(&admin).expect("the operator removes the registration");
    fixture
        .manager
        .worktree_records()
        .expect("the list passes once the registration is gone");
}

/// T11's control (§5.3: now a refusal): a whole registration nobody is
/// writing, whose `HEAD` names nothing. Git prints the record TORNOK's prefix
/// prints and the parser refuses it; nothing distinguishes it from a write in
/// flight, so it refuses at the deadline, resumably, where master returned it
/// as Git state at once.
#[test]
fn a_list_over_a_whole_registration_git_cannot_list_refuses_at_its_deadline() {
    let fixture = Fixture::created("registry-quiet-parse");
    let _alpha = fixture.add_task(&mut NoHooks, "alpha", 1);
    let admin = plant_half_written_registration(&fixture, "foreign-garbage");
    fs::remove_file(admin.join("locked")).expect("no lock");
    fs::write(admin.join("HEAD"), "garbage\n").expect("a HEAD that names nothing");
    fs::write(admin.join("commondir"), "../..\n").expect("its commondir");
    let started = std::time::Instant::now();
    let message = registry_refusal(
        fixture.manager.worktree_records(),
        "a list over a registration Git cannot list",
    );
    assert!(started.elapsed() >= REGISTRY_ACCESS_DEADLINE);
    assert!(message.contains("the last failed with"), "{message}");
}

/// A store a mode bit makes unwritable for one test, restored when the guard
/// drops. Panics when the mode bit does not bind (root, or `CAP_DAC_OVERRIDE`).
#[cfg(unix)]
fn unwritable(path: &Path) -> RestoreMode {
    use std::os::unix::fs::PermissionsExt as _;
    let restore = RestoreMode {
        path: path.to_path_buf(),
    };
    fs::set_permissions(path, fs::Permissions::from_mode(0o555)).expect("make it unwritable");
    let probe = path.join("b329-probe-write");
    if fs::create_dir(&probe).is_ok() {
        fs::remove_dir(&probe).expect("remove the probe");
        panic!(
            "prerequisite not met: the mode bit did not bind (running as root or with \
             CAP_DAC_OVERRIDE); this test needs an unprivileged user"
        );
    }
    restore
}

/// T14 (FUB-D4-OWNENTRY) through the production add: a registration of
/// another process carrying the add's own administrative name, half written
/// (`gitdir`, and a `commondir` opened and empty), on which the add's sibling
/// scan dies. Removed once the add has failed on it twice, the add passes on a
/// later attempt; kept, the add refuses at its deadline and leaves nothing at
/// the slot. Nothing tells this from the add's own failure but another
/// attempt, which the untouched destination licenses. The add whose entry is
/// removed waits to the production deadline (the record's §9.31, B14); the one
/// whose entry is kept refuses at the test build's.
#[test]
fn an_add_whose_sibling_scan_meets_a_torn_entry_of_its_own_name_is_attempted_past_it() {
    for (windows, label) in [(Some(2_usize), "two"), (None, "every")] {
        let fixture = Fixture::created(&format!("registry-own-entry-{label}"));
        let _deadline = windows.map(|_| {
            super::RegistryDeadline::hold(
                fixture.manager.common_git_dir(),
                PRODUCTION_REGISTRY_DEADLINE,
            )
        });
        let _alpha = fixture.add_task(&mut NoHooks, "alpha", 1);
        let beta = fixture.task("beta", 1);
        fixture
            .manager
            .write_intent(&mut NoHooks, &beta)
            .expect("the intent");
        let own = fixture
            .manager
            .slot_path(&beta)
            .file_name()
            .expect("a slot has a name")
            .to_os_string();
        let admin = fixture
            .manager
            .common_git_dir()
            .join("worktrees")
            .join(&own);
        let gitdir = fixture.root.join("foreign-same-name").join(".git");
        let mut hooks = AtBefore::new(beta.add_site(), || {
            fs::create_dir_all(&admin).expect("the foreign registration");
            fs::write(
                admin.join("gitdir"),
                format!("{}\n", as_git_writes_it(&gitdir)),
            )
            .expect("its gitdir");
            fs::write(admin.join("commondir"), b"").expect("its commondir, opened and not written");
        });
        let common = fixture.manager.common_git_dir().to_path_buf();
        let before = contended_attempts(&common);
        let remover = windows.map(|windows| {
            let (admin, common) = (admin.clone(), common.clone());
            std::thread::spawn(move || {
                let mut seen = before;
                while seen < before + windows {
                    seen = await_contended(&common, seen);
                }
                fs::remove_dir_all(&admin).expect("the foreign process removes its registration");
                seen
            })
        });
        let started = std::time::Instant::now();
        let result = fixture
            .manager
            .add_worktree(&mut hooks, &beta, &fixture.head);
        let took = started.elapsed();
        match remover {
            Some(remover) => {
                let seen = remover.join().expect("the remover");
                result.expect("the add passes once the torn entry is gone");
                assert!(seen >= before + 2, "{label}: it failed on the entry twice");
            }
            None => {
                let message = registry_refusal(result, "an add whose own name stays torn");
                assert!(took >= REGISTRY_ACCESS_DEADLINE, "{took:?}");
                assert!(message.contains("commondir"), "{message}");
                assert!(
                    !fixture.manager.slot_path(&beta).exists(),
                    "a refused add leaves no destination it made"
                );
                assert!(
                    admin.exists(),
                    "and the other process's entry is not its to touch"
                );
            }
        }
    }
}

/// `git` with `input` on its stdin, for the plumbing that builds a tree no
/// porcelain command will.
fn git_with_input(repo: &Path, args: &[&str], input: &[u8]) -> String {
    use std::io::Write as _;
    let mut child = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("run git");
    child
        .stdin
        .take()
        .expect("git's stdin")
        .write_all(input)
        .expect("write git's stdin");
    let output = child.wait_with_output().expect("git's output");
    assert!(output.status.success(), "git {args:?}");
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// T15's FUB-D6-INODE shapes (Unix): the destination's parent cannot be
/// written, so neither Git's junk removal nor this access can remove the
/// destination, and a failure after the takeover leaves it there, empty.
/// `inode-parent`: an existing empty destination, FUB-D5-GENUINE's tree.
/// `inode-both`: the destination itself cannot be written either, and a valid
/// commit. Each refuses after one attempt and the slot holds the empty
/// directory; with the parent writable again, the slot's forced removal takes
/// it, binding nothing.
#[cfg(unix)]
#[test]
fn an_add_whose_destination_cannot_be_removed_refuses_after_one_attempt_and_keeps_it() {
    use std::os::unix::fs::PermissionsExt as _;
    for (label, both) in [("inode-parent", false), ("inode-both", true)] {
        let fixture = Fixture::created(&format!("registry-{label}"));
        let _alpha = fixture.add_task(&mut NoHooks, "alpha", 1);
        let commit = if both {
            fixture.head.clone()
        } else {
            commit_of(&fixture, &tree_with_a_git_path(&fixture))
        };
        let beta = fixture.task("beta", 1);
        fixture
            .manager
            .write_intent(&mut NoHooks, &beta)
            .expect("the intent");
        let slot = fixture.manager.slot_path(&beta);
        fs::create_dir_all(&slot).expect("an existing empty destination");
        let restore_slot = RestoreMode { path: slot.clone() };
        if both {
            fs::set_permissions(&slot, fs::Permissions::from_mode(0o555))
                .expect("the destination unwritable");
        }
        let parent = slot.parent().expect("the slot's parent").to_path_buf();
        let restore = unwritable(&parent);
        let common = fixture.manager.common_git_dir().to_path_buf();
        let before = contended_attempts(&common);
        let result = fixture.manager.add_worktree(&mut NoHooks, &beta, &commit);
        let left = AtDestination::read(&slot);
        drop(restore);
        drop(restore_slot);
        let message = registry_refusal(result, label);
        assert_eq!(
            contended_attempts(&common),
            before,
            "{label}: one attempt, never attempted again"
        );
        assert!(
            message.contains("cannot remove"),
            "{label}: the removal proof failed: {message}"
        );
        assert!(
            matches!(left, AtDestination::EmptyDirectory),
            "{label}: the slot holds the empty directory"
        );
        fixture
            .manager
            .remove_worktree(&mut NoHooks, &beta)
            .expect("the forced removal takes an empty directory that binds nothing");
        assert!(!slot.exists(), "{label}");
    }
}

/// T20 (`torn-parent`, R′): a torn foreign registration fails the add's
/// sibling scan before Git takes the destination over, and the destination's
/// parent cannot be written, so the access cannot prove the destination
/// untouched by removing it. It refuses after one attempt, never Git; under
/// round 6's `Return` (option (i)) the scan's registry error would have come
/// back as Git state.
#[cfg(unix)]
#[test]
fn an_add_beside_a_torn_entry_whose_destination_cannot_be_removed_refuses_and_is_never_git() {
    let fixture = Fixture::created("registry-torn-parent");
    let _alpha = fixture.add_task(&mut NoHooks, "alpha", 1);
    let foreign = fixture.add_task(&mut NoHooks, "foreign", 1);
    let foreign_path = fixture.manager.slot_path(&foreign);
    let beta = fixture.task("beta", 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &beta)
        .expect("the intent");
    let slot = fixture.manager.slot_path(&beta);
    fs::create_dir_all(&slot).expect("an existing empty destination");
    let restore = unwritable(slot.parent().expect("the slot's parent"));
    let common = fixture.manager.common_git_dir().to_path_buf();
    let before = contended_attempts(&common);
    let mut hooks = AtBefore::new(beta.add_site(), || {
        tear_registration(&fixture.manager, &foreign_path);
    });
    let result = fixture
        .manager
        .add_worktree(&mut hooks, &beta, &fixture.head);
    drop(restore);
    let message = registry_refusal(result, "an add beside a torn entry");
    assert_eq!(contended_attempts(&common), before, "after one attempt");
    assert!(message.contains("commondir"), "{message}");
}

/// T16 (§8.2, FUB-D8-POPULATED): after the add's gate has passed, a
/// destination that is not an empty directory when the access begins is Git
/// state at once, before `git worktree add` runs. The reviewers' construction:
/// beside it, a sibling torn — after the gate's list, at the add's `Before`
/// hook — so that Git's sibling scan, which runs before Git checks the
/// destination, would die on it. The answer names the destination, never the
/// sibling's `commondir`; the store and what was at the destination are
/// untouched. A sibling already torn when the gate lists the registry is met
/// by the gate first
/// (`a_populated_destination_beside_a_registration_already_torn_meets_the_gate_first`).
#[test]
fn an_add_whose_destination_is_not_an_empty_directory_is_git_state_before_git_worktree_add() {
    for (label, file) in [("directory-holding-entries", false), ("file", true)] {
        let fixture = Fixture::created(&format!("registry-populated-{label}"));
        let foreign = fixture.add_task(&mut NoHooks, "foreign", 1);
        let foreign_path = fixture.manager.slot_path(&foreign);
        let beta = fixture.task("beta", 1);
        fixture
            .manager
            .write_intent(&mut NoHooks, &beta)
            .expect("the intent");
        let slot = fixture.manager.slot_path(&beta);
        if file {
            fs::write(&slot, b"a file at the slot\n").expect("a file at the destination");
        } else {
            fs::create_dir_all(&slot).expect("the destination");
            fs::write(slot.join("leftover"), b"x\n").expect("an entry in it");
        }
        let common = fixture.manager.common_git_dir().to_path_buf();
        let before = contended_attempts(&common);
        let store = std::cell::RefCell::new(None);
        let mut hooks = AtBefore::new(beta.add_site(), || {
            tear_registration(&fixture.manager, &foreign_path);
            *store.borrow_mut() = Some(store_listing(&fixture));
        });
        let started = std::time::Instant::now();
        let error = fixture
            .manager
            .add_worktree(&mut hooks, &beta, &fixture.head)
            .expect_err("a populated destination is refused");
        let took = started.elapsed();
        let store = store
            .into_inner()
            .expect("the sibling was torn at the add's Before hook");
        match &error {
            UpstrokeError::Git { message } => {
                assert!(
                    message.contains(&slot.display().to_string())
                        && message.contains("`git worktree add` did not run")
                        && !message.contains("commondir"),
                    "{label}: names the destination, not the sibling: {message}"
                );
            }
            other => panic!("{label}: Git state, not {other:?}"),
        }
        assert!(
            took < REGISTRY_ACCESS_DEADLINE,
            "{label}: at once: {took:?}"
        );
        assert_eq!(contended_attempts(&common), before, "{label}: no attempt");
        assert_eq!(
            store_listing(&fixture),
            store,
            "{label}: the store is untouched"
        );
        if file {
            assert_eq!(fs::read(&slot).expect("the file"), b"a file at the slot\n");
        } else {
            assert!(slot.join("leftover").exists(), "{label}: the entry is kept");
        }
    }
}

/// T16, the order (the record's §9.13, R4): the add's gate lists the registry
/// before the destination is read. So a destination already populated beside
/// a sibling already torn meets the sibling first: the gate's list is attempted
/// again to its deadline and refuses as the registry's, naming the sibling's
/// `commondir`, never Git state naming the destination, and what is at the
/// destination stays. The populated answer of
/// `an_add_whose_destination_is_not_an_empty_directory_is_git_state_before_git_worktree_add`
/// holds after a gate that passed.
#[test]
fn a_populated_destination_beside_a_registration_already_torn_meets_the_gate_first() {
    let fixture = Fixture::created("registry-populated-gate-first");
    let foreign = fixture.add_task(&mut NoHooks, "foreign", 1);
    let beta = fixture.task("beta", 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &beta)
        .expect("the intent");
    let slot = fixture.manager.slot_path(&beta);
    fs::create_dir_all(&slot).expect("the destination");
    fs::write(slot.join("paid-output"), b"keep\n").expect("an entry in it");
    tear_registration(&fixture.manager, &fixture.manager.slot_path(&foreign));
    let common = fixture.manager.common_git_dir().to_path_buf();
    let before = contended_attempts(&common);
    let result = fixture
        .manager
        .add_worktree(&mut NoHooks, &beta, &fixture.head);
    let message = registry_refusal(result, "a populated destination beside a torn sibling");
    assert!(
        message.contains("commondir") && !message.contains(&slot.display().to_string()),
        "the gate's list names the sibling, never the destination: {message}"
    );
    assert!(
        contended_attempts(&common) > before,
        "the gate's list was attempted again"
    );
    assert_eq!(
        fs::read(slot.join("paid-output")).expect("the destination's entry"),
        b"keep\n",
        "what was at the destination stays"
    );
}

/// T16, the link case (§8.2): Git's own check follows a link to an empty
/// directory and checks out through it, and the destination step refuses it
/// before `git worktree add` runs. Through the funnel a link at the slot is
/// refused first by the
/// acted-through walk (`SlotCheckoutEntry`), so the destination step is
/// witnessed directly; the walk's refusal is witnessed beside it.
#[cfg(unix)]
#[test]
fn a_destination_that_is_a_link_to_an_empty_directory_is_refused_before_git() {
    let fixture = Fixture::created("registry-destination-link");
    let beta = fixture.task("beta", 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &beta)
        .expect("the intent");
    let slot = fixture.manager.slot_path(&beta);
    let target = fixture.root.join("link-target");
    fs::create_dir_all(&target).expect("an empty directory");
    fs::create_dir_all(slot.parent().expect("the slot's parent")).expect("tasks/");
    std::os::unix::fs::symlink(&target, &slot).expect("a link at the slot");
    match Destination::prepare(&slot) {
        Err(UpstrokeError::Git { message }) => assert!(
            message.contains("a link or reparse point")
                && message.contains("`git worktree add` did not run"),
            "{message}"
        ),
        Err(other) => panic!("Git state, not {other:?}"),
        Ok(_) => panic!("a link to an empty directory is not a destination this access made"),
    }
    let error = fixture
        .manager
        .add_worktree(&mut NoHooks, &beta, &fixture.head)
        .expect_err("the funnel refuses a link at the slot");
    assert!(
        refusal_of(&error).contains("symlink or reparse point"),
        "the acted-through walk refuses it first: {}",
        refusal_of(&error)
    );
    assert!(
        fs::read_dir(&target)
            .expect("the link's target")
            .next()
            .is_none(),
        "nothing was written through the link"
    );
}

/// T16: after an untouched failure the destination is a new empty directory,
/// removed and made again by the removal proof. The destination is made by
/// hand first with a mode no `mkdir` here gives, a torn sibling fails the
/// first attempt, and once the access has answered `Attempt` the destination
/// is read: an empty directory with the ordinary mode, which only its removal
/// and making again explain. The access is held at that answer until the
/// destination has been read ([`hold_next_contended`]), so no second attempt
/// and veto can remove it under the read. Then the sibling is repaired, the
/// access released, and the add passes. The add waits to the production
/// deadline (the record's §9.31, B14).
#[cfg(unix)]
#[test]
fn after_an_untouched_failure_the_destination_is_removed_and_made_again() {
    use std::os::unix::fs::PermissionsExt as _;
    let fixture = Fixture::created("registry-destination-again");
    let _deadline = super::RegistryDeadline::hold(
        fixture.manager.common_git_dir(),
        PRODUCTION_REGISTRY_DEADLINE,
    );
    let foreign = fixture.add_task(&mut NoHooks, "foreign", 1);
    let foreign_path = fixture.manager.slot_path(&foreign);
    let foreign_admin = super::fixture::registration_of(&fixture.manager, &foreign_path);
    let beta = fixture.task("beta", 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &beta)
        .expect("the intent");
    let slot = fixture.manager.slot_path(&beta);
    fs::create_dir_all(&slot).expect("an existing empty destination");
    fs::set_permissions(&slot, fs::Permissions::from_mode(0o711)).expect("a mark on it");
    let common = fixture.manager.common_git_dir().to_path_buf();
    let before = contended_attempts(&common);
    let release = hold_next_contended(&common);
    let observer = {
        let (common, slot, foreign_admin) = (common.clone(), slot.clone(), foreign_admin.clone());
        std::thread::spawn(move || {
            await_contended(&common, before);
            let mode = fs::symlink_metadata(&slot)
                .map(|metadata| metadata.permissions().mode() & 0o777)
                .ok();
            let empty = matches!(AtDestination::read(&slot), AtDestination::EmptyDirectory);
            fs::write(foreign_admin.join("commondir"), "../..\n").expect("repair the sibling");
            fs::remove_file(foreign_admin.join("locked")).expect("and unlock it");
            drop(release);
            (mode, empty)
        })
    };
    let mut hooks = AtBefore::new(beta.add_site(), || {
        tear_registration(&fixture.manager, &foreign_path);
    });
    fixture
        .manager
        .add_worktree(&mut hooks, &beta, &fixture.head)
        .expect("the add passes once the sibling is whole");
    let (mode, empty) = observer.join().expect("the observer");
    assert!(
        empty,
        "after the untouched failure the destination is an empty directory"
    );
    assert_ne!(
        mode,
        Some(0o711),
        "and a new one: the removal proof removed the marked directory and made it again"
    );
}

/// T17 (§5.3, round 6's form): an intent, an empty directory at its slot and
/// no registration store at all — what a coordinator killed after making an
/// add's destination leaves when the repository has no other linked checkout.
/// The forced removal binds nothing for the empty directory and takes it,
/// where master's scan answered the store's absence as an I/O error on every
/// attempt. A populated slot whose `.git` names no entry of this
/// repository's store still refuses with no store; one whose `.git` names an
/// entry of it converges (closure 3 of the external-prune follow-up,
/// `a_missing_stored_worktree_directory_converges_removing_only_the_checkout`).
#[test]
fn a_removal_with_no_store_takes_an_empty_destination_and_still_refuses_a_checkout() {
    let fixture = Fixture::created("registry-store-absent");
    let beta = fixture.task("beta", 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &beta)
        .expect("the intent");
    let slot = fixture.manager.slot_path(&beta);
    fs::create_dir_all(&slot).expect("the empty destination");
    let store = fixture.manager.common_git_dir().join("worktrees");
    let _ = fs::remove_dir(&store);
    assert!(!store.exists(), "the repository has no registration store");
    fixture
        .manager
        .remove_worktree(&mut NoHooks, &beta)
        .expect("the forced removal takes the empty destination");
    assert!(!slot.exists(), "and the slot is gone");

    fs::create_dir_all(&slot).expect("a populated slot");
    fs::write(
        slot.join(".git"),
        b"gitdir: /nowhere/.git/worktrees/kbeta-g1\n",
    )
    .expect("a checkout's .git file");
    let message = registry_refusal(
        fixture.manager.remove_worktree(&mut NoHooks, &beta),
        "a populated slot with no store",
    );
    assert!(
        message.contains("failed to read"),
        "the scan's I/O refusal: {message}"
    );
    assert!(slot.join(".git").exists(), "nothing was removed");
}

/// T22 (§6.5, FUB-D6-STATICRESUME): `WorkspaceManager::derive` over a
/// registration Git's list dies on — an add killed while it wrote `commondir`
/// — refuses as a registry refusal after its deadline, and writes nothing; the
/// operator's remedy (remove the registration directory and the checkout it
/// names) lets it derive again. `PR5-RD-002-RESUME-DERIVES-THROUGH-A-TORN-ENUMERATION`
/// is retained: this changes only the refusal's variant and its delay.
#[test]
fn derive_over_a_registration_the_list_dies_on_refuses_and_the_operators_remedy_clears_it() {
    let fixture = Fixture::created("registry-static-derive");
    let alpha = fixture.add_task(&mut NoHooks, "alpha", 1);
    let checkout = fixture.manager.slot_path(&alpha);
    let admin = tear_registration(&fixture.manager, &checkout);
    let before = tree_bytes(&fixture.root);
    let started = std::time::Instant::now();
    let message = registry_refusal(
        WorkspaceManager::derive(
            &fixture.base,
            &fixture.private,
            super::fixture::RUN_ID,
            "inc-2",
        ),
        "derive over a torn registration",
    );
    assert!(started.elapsed() >= REGISTRY_ACCESS_DEADLINE);
    assert!(message.contains("commondir"), "{message}");
    assert_eq!(tree_bytes(&fixture.root), before, "derive wrote nothing");
    fs::remove_dir_all(&admin).expect("the operator removes the registration directory");
    fs::remove_dir_all(&checkout).expect("and the checkout it names");
    WorkspaceManager::derive(
        &fixture.base,
        &fixture.private,
        super::fixture::RUN_ID,
        "inc-2",
    )
    .expect("derive passes once the registration is gone");
}

/// Write `script` as an executable file at `path`.
#[cfg(unix)]
fn executable(path: &Path, script: &str) {
    use std::os::unix::fs::PermissionsExt as _;
    fs::write(path, script).expect("the script");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("executable");
}

/// Configure a required smudge filter named `driver` for every path of the
/// repository, through `info/attributes`, so that any checkout of any tree
/// runs it: `smudge` is the command.
#[cfg(unix)]
fn require_smudge_filter(fixture: &Fixture, driver: &str, smudge: &Path) {
    let info = fixture.manager.common_git_dir().join("info");
    fs::create_dir_all(&info).expect("info/");
    fs::write(info.join("attributes"), format!("* filter={driver}\n")).expect("info/attributes");
    git(
        &fixture.base,
        &[
            "config",
            &format!("filter.{driver}.smudge"),
            &smudge.to_string_lossy(),
        ],
    );
    git(
        &fixture.base,
        &["config", &format!("filter.{driver}.clean"), "cat"],
    );
    git(
        &fixture.base,
        &["config", &format!("filter.{driver}.required"), "true"],
    );
}

/// T5 (§2.5, §3.5): no engine removal prunes. A registration of another
/// process caught between its `mkdir` and its `locked` — an entry with neither
/// `locked` nor `gitdir`, which `git worktree prune` deletes whatever its age —
/// survives a removal of an engine slot, which removes its own registration
/// directly. The store goes only with its last registration: a removal that
/// leaves another entry keeps it, and the last one's removal takes it, as
/// `git worktree prune` did.
#[test]
fn no_removal_prunes_another_processs_registration_and_the_store_goes_only_when_empty() {
    let fixture = Fixture::created("registry-no-prune");
    let alpha = fixture.add_task(&mut NoHooks, "alpha", 1);
    let beta = fixture.add_task(&mut NoHooks, "beta", 1);
    let store = fixture.manager.common_git_dir().join("worktrees");
    let in_flight = store.join("foreign-add-in-flight");
    fs::create_dir_all(&in_flight).expect("another process's add, before its locked");
    fixture
        .manager
        .remove_worktree(&mut NoHooks, &alpha)
        .expect("remove alpha");
    assert!(
        in_flight.is_dir(),
        "the other process's entry in flight survives the removal"
    );
    fs::remove_dir(&in_flight).expect("the other process's add fails and removes its junk");
    // Git names a registration after its checkout's basename, which is
    // beta's instance under this incarnation's tag.
    let beta_admin = store.join(
        fixture
            .manager
            .slot_path(&beta)
            .file_name()
            .expect("an instance path has a final component"),
    );
    assert!(beta_admin.is_dir(), "beta is still registered");
    fixture
        .manager
        .remove_worktree(&mut NoHooks, &beta)
        .expect("remove beta");
    assert!(
        !store.exists(),
        "the last registration's removal took the emptied store"
    );
}

// ---------------------------------------------------------------------------
// #329: two processes in one repository's registry (T1, T3, and the
// two-process forms of claim 1), each child a `LinkedChild` of this binary
// ---------------------------------------------------------------------------

/// The child of the two-process registry tests: one coordinator's registry
/// work in one checkout of the parent's repository. It takes that checkout's
/// worktree lock and its own run's lock, derives a manager over its own run,
/// says it is ready, waits for `GO`, runs `B329_CYCLES` snapshot add-and-remove
/// cycles through the production funnels, saying `B329_CYCLE` and the round
/// after each one ([`result_through_cycles`]), and reports how many failed and
/// each failure, on one line each. Its manager's accesses wait to the
/// production deadline (the record's §9.31, B14): they race the other
/// processes' registry writes.
#[test]
#[ignore = "linked child of the two-process registry tests"]
fn registry_cycles_child() {
    let link = super::fixture::ParentLink::attach();
    let var = |name: &str| std::env::var_os(name).unwrap_or_else(|| panic!("{name} is set"));
    let base = PathBuf::from(var("B329_BASE"));
    let private = PathBuf::from(var("B329_PRIVATE"));
    let number: u32 = var("B329_NUMBER")
        .to_string_lossy()
        .parse()
        .expect("a process number");
    let cycles: u32 = var("B329_CYCLES")
        .to_string_lossy()
        .parse()
        .expect("a cycle count");
    let run_id = format!("01KZB329{number:018}");
    let _worktree = crate::rundir::WorktreeLock::acquire(&base)
        .expect("this checkout's worktree lock: one coordinator per checkout");
    let public = crate::rundir::public_dir(&base, &run_id);
    fs::create_dir_all(&public).expect("the run's public directory");
    let _run = crate::rundir::RunLock::acquire(&public).expect("the run's lock");
    let manager = WorkspaceManager::derive(&base, &private, &run_id, &format!("inc-{number}"))
        .expect("a manager over this run, in the shared repository");
    let _deadline =
        super::RegistryDeadline::hold(manager.common_git_dir(), PRODUCTION_REGISTRY_DEADLINE);
    manager
        .create_execution_root(&mut NoHooks)
        .expect("the execution root");
    let head = oid(&git(&base, &["rev-parse", "HEAD"]));
    link.send(&format!("B329_READY {number}"));
    let go = link.recv_within(super::fixture::LINK_BOUND);
    assert_eq!(
        go.as_deref(),
        Some("GO"),
        "the parent starts every process at once"
    );
    let mut failures = Vec::new();
    for round in 1..=cycles {
        let name = SnapshotName::gates(number, 0, round);
        match manager.add_snapshot(&mut NoHooks, &name, &SnapshotInput::Commit(head.clone())) {
            Ok(snapshot) => {
                if let Err(error) = manager.remove_snapshot(&mut NoHooks, &snapshot) {
                    failures.push(format!("removing {name}: {error}"));
                }
            }
            Err(error) => failures.push(format!("adding {name}: {error}")),
        }
        link.send(&format!("B329_CYCLE {number} {round}"));
    }
    link.send(&format!(
        "B329_RESULT {number} cycles={cycles} failures={}",
        failures.len()
    ));
    for failure in &failures {
        link.send(&format!(
            "B329_FAILURE {number} {}",
            failure.replace(['\n', '\r'], " ")
        ));
    }
    link.send(&format!("B329_DONE {number}"));
}

/// The child that writes one registration of the parent's repository the way
/// `git worktree add` does, file by file, and stops half way: the entry's
/// directory, `locked`, `gitdir`, the checkout's `.git`, `HEAD` written and
/// `commondir` opened and empty — the state Git leaves when it is killed while
/// it writes `commondir`. It says so and waits for its parent: told
/// `FINISH`, it writes `commondir` and unlinks `locked`, as the add does, and
/// ends; killed, it leaves the registration torn, as a dead writer does; and
/// told `WHOLE-UNLISTABLE`, it writes a whole registration Git cannot list (a
/// `HEAD` that names nothing) and ends, leaving a registration nobody writes.
#[test]
#[ignore = "linked child of the two-process registry tests"]
fn registry_writer_child() {
    let link = super::fixture::ParentLink::attach();
    let var = |name: &str| std::env::var_os(name).unwrap_or_else(|| panic!("{name} is set"));
    let admin = PathBuf::from(var("B329_ADMIN"));
    let checkout = PathBuf::from(var("B329_CHECKOUT"));
    let head = var("B329_HEAD").to_string_lossy().into_owned();
    fs::create_dir_all(&admin).expect("the entry's directory");
    fs::write(admin.join("locked"), "initializing\n").expect("its locked");
    fs::create_dir_all(&checkout).expect("its checkout");
    fs::write(
        admin.join("gitdir"),
        format!("{}\n", as_git_writes_it(&checkout.join(".git"))),
    )
    .expect("its gitdir");
    fs::write(
        checkout.join(".git"),
        format!("gitdir: {}\n", as_git_writes_it(&admin)),
    )
    .expect("the checkout's .git");
    fs::write(admin.join("HEAD"), format!("{head}\n")).expect("its HEAD");
    fs::write(admin.join("commondir"), b"").expect("its commondir, opened and not yet written");
    link.send("B329_TORN");
    match link.recv_within(super::fixture::LINK_BOUND).as_deref() {
        Some("FINISH") => {
            fs::write(admin.join("commondir"), "../..\n").expect("the writer writes commondir");
            fs::remove_file(admin.join("locked")).expect("and unlocks the entry");
            link.send("B329_FINISHED");
        }
        Some("WHOLE-UNLISTABLE") => {
            fs::write(admin.join("commondir"), "../..\n").expect("commondir");
            fs::write(admin.join("HEAD"), "garbage\n").expect("a HEAD that names nothing");
            fs::remove_file(admin.join("locked")).expect("unlocked");
            link.send("B329_WHOLE");
        }
        other => panic!("an instruction from the parent, not {other:?}"),
    }
}

/// Claim 1, a write a dead process left torn, across two processes: the writer
/// is killed (the bounded `LinkedChild::kill`) inside its registration write.
/// Every access over the store then fails on the torn entry on every attempt:
/// a list and an add each refuse at their deadline, resumably, never as Git
/// state, and the add leaves nothing at its slot. The operator's remedy —
/// remove the registration and the checkout it names, once no process writes
/// it — clears it.
#[test]
fn accesses_over_a_registration_a_dead_process_left_torn_refuse_and_are_never_git_state() {
    let fixture = Fixture::created("registry-dead-writer");
    let _alpha = fixture.add_task(&mut NoHooks, "alpha", 1);
    let beta = fixture.task("beta", 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &beta)
        .expect("the intent");
    let (child, _lines, admin, _stderr) = torn_by_another_process(&fixture, "dead-writer");
    let _status = child.kill();
    assert!(
        admin.join("locked").exists(),
        "the dead writer left its entry torn"
    );
    let message = registry_refusal(
        fixture.manager.worktree_records(),
        "a list over a dead writer's torn entry",
    );
    assert!(message.contains("commondir"), "{message}");
    let message = registry_refusal(
        fixture
            .manager
            .add_worktree(&mut NoHooks, &beta, &fixture.head),
        "an add over a dead writer's torn entry",
    );
    assert!(message.contains("commondir"), "{message}");
    assert!(!fixture.manager.slot_path(&beta).exists());
    fs::remove_dir_all(&admin).expect("the operator removes the registration");
    fs::remove_dir_all(fixture.root.join("dead-writer-checkout")).expect("and its checkout");
    fixture
        .manager
        .add_worktree(&mut NoHooks, &beta, &fixture.head)
        .expect("the add passes once the torn entry is gone");
}

/// T10 (the legacy writer beside the manager): the legacy engine's gate
/// snapshots, added and dropped in a linked checkout by four threads, beside
/// the manager's snapshot cycles in the main checkout on four threads. The
/// legacy accesses are follow-up D's and are counted, not asserted; the
/// manager has no failure.
///
/// **Its accesses wait to the production deadline** (the record's §9.30.10,
/// B13). Under the test build's 500 ms, one attempt the platform makes slow
/// can spend the whole deadline: on the persistent Windows guest, under the
/// suite's load, an add's one attempt failed on another add's registration in
/// flight after the deadline had passed, and the access refused with no second
/// attempt, which is the retry this test exists to exercise.
#[test]
fn the_manager_never_fails_beside_the_legacy_engines_gate_snapshots() {
    const THREADS: u32 = 4;
    const ROUNDS: u32 = 40;
    let fixture = Fixture::created("registry-legacy-beside");
    let _deadline = super::RegistryDeadline::hold(
        fixture.manager.common_git_dir(),
        PRODUCTION_REGISTRY_DEADLINE,
    );
    let linked = fixture.root.join("legacy-checkout");
    git_os(
        &fixture.base,
        &[
            OsStr::new("worktree"),
            OsStr::new("add"),
            OsStr::new("-q"),
            OsStr::new("--detach"),
            linked.as_os_str(),
            OsStr::new(&fixture.head),
        ],
    );
    let legacy = crate::workspace::Workspace::open(&linked).expect("the legacy workspace");
    let tree = git(&linked, &["rev-parse", "HEAD^{tree}"]);
    let parent = git(&linked, &["rev-parse", "HEAD"]);
    let legacy_failures = std::sync::atomic::AtomicUsize::new(0);
    let failures: Vec<String> = std::thread::scope(|scope| {
        for thread in 0..THREADS {
            let (legacy, tree, parent, counted) = (&legacy, &tree, &parent, &legacy_failures);
            let store = fixture.root.join(format!("legacy-store-{thread}"));
            scope.spawn(move || {
                for _ in 0..ROUNDS {
                    match legacy.gate_snapshot_for_candidate_in_store(parent, tree, &store) {
                        Ok(snapshot) => drop(snapshot),
                        Err(_) => {
                            counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        }
                    }
                }
            });
        }
        let workers: Vec<_> = (0..THREADS)
            .map(|thread| {
                let manager = fixture.manager.clone();
                let head = fixture.head.clone();
                scope.spawn(move || {
                    let mut failures = Vec::new();
                    for round in 1..=ROUNDS {
                        let name = SnapshotName::gates(thread, 0, round);
                        match manager.add_snapshot(
                            &mut NoHooks,
                            &name,
                            &SnapshotInput::Commit(oid(&head)),
                        ) {
                            Ok(snapshot) => {
                                if let Err(error) = manager.remove_snapshot(&mut NoHooks, &snapshot)
                                {
                                    failures.push(format!("removing {name}: {error}"));
                                }
                            }
                            Err(error) => failures.push(format!("adding {name}: {error}")),
                        }
                    }
                    failures
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().expect("a manager thread"))
            .collect()
    });
    eprintln!(
        "b329 T10: legacy gate snapshot failures beside the manager: {} of {}",
        legacy_failures.load(std::sync::atomic::Ordering::SeqCst),
        THREADS * ROUNDS
    );
    assert!(failures.is_empty(), "{failures:#?}");
}

/// T18 (FUB-D5-SPELLING): T14's interleaving on a repository whose `.git` is a
/// link to a directory of another name. Nothing reads Git's text, so no
/// spelling of the store can be missed: the add is attempted past its own
/// name's torn entry. It waits to the production deadline (the record's
/// §9.31, B14).
#[cfg(unix)]
#[test]
fn an_add_in_a_repository_whose_git_dir_is_a_link_is_attempted_past_a_torn_entry_of_its_name() {
    let tree = scratch("registry-spelling");
    let root = tree.path();
    let base = root.join("repo");
    let private = root.join("private");
    fs::create_dir_all(&base).expect("repo");
    fs::create_dir_all(&private).expect("private root");
    git(&base, &["init", "-q", "-b", "main", "--object-format=sha1"]);
    git(&base, &["config", "user.email", "tests@upstroke.local"]);
    git(&base, &["config", "user.name", "upstroke tests"]);
    git(&base, &["config", "core.autocrlf", "false"]);
    fs::write(base.join("a.txt"), "one\n").expect("a file");
    git(&base, &["add", "-A"]);
    git(&base, &["commit", "-q", "-m", "seed"]);
    let head = git(&base, &["rev-parse", "HEAD"]);
    fs::rename(base.join(".git"), root.join("elsewhere.gitdir")).expect("move the git dir");
    std::os::unix::fs::symlink(root.join("elsewhere.gitdir"), base.join(".git"))
        .expect("link .git to a directory of another name");
    fs::create_dir_all(crate::rundir::public_dir(&base, super::fixture::RUN_ID))
        .expect("public dir");
    let manager = WorkspaceManager::derive(&base, &private, super::fixture::RUN_ID, "inc-1")
        .expect("a manager over it");
    let _deadline =
        super::RegistryDeadline::hold(manager.common_git_dir(), PRODUCTION_REGISTRY_DEADLINE);
    manager
        .create_execution_root(&mut NoHooks)
        .expect("the execution root");
    let beta = Slot::Task {
        key: "beta".to_owned(),
        generation: 1,
    };
    manager
        .write_intent(&mut NoHooks, &beta)
        .expect("the intent");
    let own = manager
        .slot_path(&beta)
        .file_name()
        .expect("a slot has a name")
        .to_os_string();
    let admin = manager.common_git_dir().join("worktrees").join(&own);
    let gitdir = root.join("foreign-same-name").join(".git");
    let mut hooks = AtBefore::new(beta.add_site(), || {
        fs::create_dir_all(&admin).expect("the foreign registration");
        fs::write(
            admin.join("gitdir"),
            format!("{}\n", as_git_writes_it(&gitdir)),
        )
        .expect("its gitdir");
        fs::write(admin.join("commondir"), b"").expect("its commondir, opened and not written");
    });
    let common = manager.common_git_dir().to_path_buf();
    let before = contended_attempts(&common);
    let remover = {
        let (admin, common) = (admin.clone(), common.clone());
        std::thread::spawn(move || {
            let seen = await_contended(&common, before);
            fs::remove_dir_all(&admin).expect("the foreign process removes its registration");
            seen
        })
    };
    manager
        .add_worktree(&mut hooks, &beta, &head)
        .expect("the add passes once the torn entry is gone");
    assert!(remover.join().expect("the remover") > before);
}

// ---------------------------------------------------------------------------
// The bounded `LinkedChild` (PR328-LINKED-CHILD-KILL-WAITS-WITHOUT-A-DEADLINE)
// ---------------------------------------------------------------------------

/// The linked child the next test's kill cannot end: it ignores its link
/// closing, as a child busy elsewhere does, and ends when its parent does, or
/// after a minute.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "linked child of linked_child_whose_kill_is_refused_child"]
fn linked_child_that_waits_on_its_parent_child() {
    let link = super::fixture::ParentLink::attach();
    link.send("B329_WAITING");
    // SAFETY: `getppid` takes no argument and cannot fail.
    let parent = unsafe { libc::getppid() };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    // SAFETY: as above.
    while std::time::Instant::now() < deadline && unsafe { libc::getppid() } == parent {
        super::fixture::rest(std::time::Duration::from_millis(10));
    }
}

/// The isolated caller: it starts a linked child, refuses `kill` on its own
/// thread with a seccomp policy so that `Child::kill` cannot end the child,
/// and kills it through `LinkedChild::kill`, then drops it, reporting how
/// each ended and after how long.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "isolated caller of a_linked_childs_kill_fails_its_test_within_its_bound_rather_than_wait_for_a_child_its_kill_did_not_end"]
fn linked_child_whose_kill_is_refused_child() {
    let tree = scratch("linked-kill-refused");
    let stderr = tree.path().join("child.stderr");
    let (child, lines) = super::fixture::LinkedChild::spawn(
        "workspace_manager::tests::linked_child_that_waits_on_its_parent_child",
        &[],
        &stderr,
    );
    line_from(&lines, "B329_WAITING", &stderr);
    super::fixture::refuse_syscall_on_this_thread(libc::SYS_kill, libc::EPERM);
    let panic_text = |panic: Box<dyn std::any::Any + Send>| {
        panic
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned()))
            .unwrap_or_else(|| "a panic without a message".to_owned())
    };
    let started = std::time::Instant::now();
    let killed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| child.kill()));
    let took = started.elapsed();
    let how = match killed {
        Ok(status) => format!("returned {status:?}"),
        Err(panic) => format!("failed its test: {}", panic_text(panic)),
    };
    println!("\nthe kill ended after {} ms and {how}", took.as_millis());
    let started = std::time::Instant::now();
    let dropped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(child)));
    let took = started.elapsed();
    let how = match dropped {
        Ok(()) => "returned".to_owned(),
        Err(panic) => format!("failed its test: {}", panic_text(panic)),
    };
    println!("\nthe drop ended after {} ms and {how}", took.as_millis());
}

// -----------------------------------------------------------------------
// PR11 follow-up C: a slot instance per coordinator incarnation (U)
// -----------------------------------------------------------------------
//
// The record is `48f2af7a:reviews/2026-10-02-pr11-follow-up-c-record.md`: §4.2's tag,
// §4.3's discovery, §4.5's refusing variant, §4.6's replacements for the two
// frozen oracles that U makes vacuous, §4.7's untagged names, §5.2 and §5.3's
// switches and §5.4's final sweep. Its "Implementation" section names each
// test here with the mutation that turns it red.

/// §4.3, the late add (FUC-D3-LATEADD). An earlier incarnation's Git writer
/// that had not yet run when its slot was reclaimed recreates its instance's
/// checkout and registration, and no intent; a helper writing by absolute
/// path recreates a directory alone; and a checkout can be gone while its
/// registration stays. Every walk reaches each through `intents()`, as a
/// logical slot, and removes it with the slot, whether or not the successor
/// has an instance of that slot of its own; the successor's own stands.
#[test]
fn an_earlier_incarnations_instance_with_no_intent_is_found_by_every_walk() {
    let fixture = Fixture::created("instance-late-add");
    let earlier = of_incarnation(&fixture, "inc-0");
    let shared = fixture.task("alpha", 1);
    let own_only = fixture.task("beta", 1);
    let theirs_only = Slot::Snapshot {
        name: SnapshotName::integration(1),
    };

    // The successor (the fixture's manager) holds alpha and beta of its own.
    for slot in [&shared, &own_only] {
        fixture
            .manager
            .write_intent(&mut NoHooks, slot)
            .expect("intent");
        fixture
            .manager
            .add_worktree(&mut NoHooks, slot, &fixture.head)
            .expect("add");
    }
    let own_paths = [
        fixture.manager.slot_path(&shared),
        fixture.manager.slot_path(&own_only),
    ];

    // The late add: the earlier incarnation's alpha and its own snapshot slot,
    // each checkout and registration, no intent.
    late_add(&fixture, &earlier.slot_path(&shared));
    late_add(&fixture, &earlier.slot_path(&theirs_only));
    // A registration whose checkout is gone, and a directory with none.
    let registration_only = Slot::Staging { sequence: 4 };
    let registration_only_path = earlier.slot_path(&registration_only);
    late_add(&fixture, &registration_only_path);
    fs::remove_dir_all(&registration_only_path).expect("the checkout goes, the registration stays");
    let directory_only = fixture.task("gamma", 2);
    create_dir(&earlier.slot_path(&directory_only));
    fs::write(
        earlier.slot_path(&directory_only).join("helper-wrote-this"),
        b"by absolute path\n",
    )
    .expect("a helper's late write");

    let mut expected = vec![
        shared.clone(),
        own_only.clone(),
        directory_only.clone(),
        registration_only.clone(),
        theirs_only.clone(),
    ];
    expected.sort();
    assert_eq!(
        fixture.manager.intents().expect("intents"),
        expected,
        "every earlier instance is a logical slot every walk enumerates, each once"
    );

    for slot in &expected {
        reclaim_slot(&fixture.manager, slot).expect("the walk removes the slot");
    }
    for slot in &expected {
        assert!(
            instance_directories_of(&fixture.manager, slot).is_empty(),
            "no instance of {slot:?} is left in its namespace"
        );
        assert!(
            registered_instances_of(&fixture.manager, slot).is_empty(),
            "and none is registered"
        );
    }
    assert!(fixture.manager.intents().expect("intents").is_empty());
    for path in own_paths {
        assert!(
            !path.exists(),
            "the walk removed the successor's own with its slot"
        );
    }
}

/// §4.7: a name with no tag was written before instances existed, and is
/// another incarnation's like any other: its intent, its checkout and its
/// registration are reclaimed with its slot.
#[test]
fn an_untagged_instance_from_before_instances_is_reclaimed_like_an_earlier_incarnations() {
    let fixture = Fixture::created("instance-untagged");
    let slot = fixture.task("alpha", 1);
    let untagged = fixture.manager.execution_root().join(slot.relative());
    let record = IntentRecord::new(
        &slot,
        None,
        super::fixture::RUN_ID.to_owned(),
        "old".to_owned(),
    )
    .expect("a record of the untagged name");
    let intent = fixture
        .manager
        .execution_root()
        .join("intents")
        .join(slot.intent_name());
    fs::write(&intent, serde_json::to_vec(&record).expect("serialize")).expect("the old intent");
    late_add(&fixture, &untagged);
    assert!(is_instance_of(&fixture.manager, &slot, &untagged));
    assert_eq!(
        fixture.manager.intents().expect("intents"),
        vec![slot.clone()]
    );

    reclaim_slot(&fixture.manager, &slot).expect("the walk reclaims the untagged instance");
    assert!(!untagged.exists() && !intent.exists());
    assert!(registered_instances_of(&fixture.manager, &slot).is_empty());
    assert!(fixture.manager.intents().expect("intents").is_empty());
}

/// §6.11's observer: every wait of a registry access the call makes is
/// counted, and the first that finds the unreadable registration removes it,
/// so the attempt after that wait reads the store whole. It never sleeps: a
/// wait that slept on the calling thread instead (`super::sleep_for`) is one it
/// never sees, and `slept_pauses` counts it.
struct HealsTheStoreAtAPause {
    admin: PathBuf,
    pauses: usize,
    healed_at: Option<usize>,
}

impl HealsTheStoreAtAPause {
    fn over(admin: PathBuf) -> Self {
        Self {
            admin,
            pauses: 0,
            healed_at: None,
        }
    }
}

impl EffectHooks for HealsTheStoreAtAPause {
    fn phase(&mut self, _site: EffectSiteId, _phase: HookPhase) -> Injection {
        Injection::Proceed
    }

    fn refusal_cause(&self) -> Option<String> {
        None
    }

    fn registry_pause(&mut self, _pause: std::time::Duration) -> Result<(), UpstrokeError> {
        self.pauses += 1;
        if self.healed_at.is_none() && self.admin.exists() {
            fs::remove_dir_all(&self.admin).unwrap_or_else(|error| {
                panic!("heal the store at {}: {error}", self.admin.display())
            });
            self.healed_at = Some(self.pauses);
        }
        Ok(())
    }
}

/// An earlier incarnation's instance of `slot` that its registration alone
/// names: the late add's checkout, then the checkout removed.
fn an_earlier_registration_only_instance(
    fixture: &Fixture,
    earlier: &WorkspaceManager,
    slot: &Slot,
) {
    late_add(fixture, &earlier.slot_path(slot));
    fs::remove_dir_all(earlier.slot_path(slot)).expect("the checkout goes, the registration stays");
}

/// §4.5, the refusing variant: nothing retains a dead instance. One that
/// cannot be removed refuses the reclaim, resumably, as any removal does, and
/// the next reclaim, once it can be removed, converges. Evaluated on the Unix
/// legs, where a mode bit binds a non-root user.
#[cfg(unix)]
#[test]
fn an_earlier_instance_that_cannot_be_removed_refuses_the_reclaim_and_the_next_converges() {
    use std::os::unix::fs::PermissionsExt as _;
    let fixture = Fixture::created("instance-unremovable");
    let earlier = of_incarnation(&fixture, "inc-0");
    let slot = fixture.task("alpha", 1);
    earlier
        .write_intent(&mut NoHooks, &slot)
        .expect("the earlier intent");
    let path = earlier
        .add_worktree(&mut NoHooks, &slot, &fixture.head)
        .expect("the earlier instance");
    let held = path.join("held");
    create_dir(&held);
    fs::write(held.join("file"), b"a writer's file\n").expect("plant a file");
    let _restore = RestoreMode { path: held.clone() };
    fs::set_permissions(&held, fs::Permissions::from_mode(0o555)).expect("make it unwritable");
    let probe = held.join("probe-write");
    if fs::write(&probe, b"x").is_ok() {
        fs::remove_file(&probe).expect("remove the probe");
        panic!(
            "prerequisite not met: the mode bit did not bind (running as root or with \
             CAP_DAC_OVERRIDE); this test needs an unprivileged user"
        );
    }

    let error = fixture
        .manager
        .remove_worktree(&mut NoHooks, &slot)
        .expect_err("an earlier instance that cannot be removed refuses the reclaim");
    assert!(
        matches!(
            &error,
            UpstrokeError::Filesystem {
                operation: "remove",
                ..
            }
        ),
        "the refusal is the removal's own: {error}"
    );
    assert!(
        earlier.intent_path(&slot).exists(),
        "its intent stays for the next reclaim"
    );

    fs::set_permissions(&held, fs::Permissions::from_mode(0o755)).expect("restore");
    reclaim_slot(&fixture.manager, &slot).expect("the next reclaim converges");
    assert!(!path.exists());
    assert!(registered_instances_of(&fixture.manager, &slot).is_empty());
    assert!(fixture.manager.intents().expect("intents").is_empty());
}

/// FUC-D5-SPLITREAD and `PR128-RESIDUE-UNREACHABLE-OBJECTS-IGNORES-THE-EXIT-STATUS`:
/// a `fsck` that fails is an error naming the command, its exit and its
/// standard error, never the empty listing it printed before it stopped, and
/// the residue classifier passes it on. A registration a killed add left torn
/// is one such failure (`fsck` reads every worktree's `HEAD` and index);
/// with the store whole again the same repository lists its unreachable
/// object.
#[test]
fn a_failed_fsck_is_an_error_naming_the_command_and_never_an_empty_listing() {
    let fixture = Fixture::created("fsck-fails-closed");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let path = fixture.manager.slot_path(&slot);
    let orphan = fixture.base.join("orphan.txt");
    fs::write(&orphan, b"an object nothing references\n").expect("orphan file");
    let object = git(
        &fixture.base,
        &["hash-object", "-w", &orphan.to_string_lossy()],
    );
    fs::remove_file(&orphan).expect("remove the file; its object stays");
    assert!(
        unreachable_objects(&fixture.base)
            .expect("fsck over a whole store")
            .contains(&object),
        "the control: the listing names the planted object"
    );

    let admin = tear_registration(&fixture.manager, &path);
    let error = unreachable_objects(&fixture.base).expect_err("a failed fsck is an error");
    let message = error.to_string();
    assert!(
        message.contains("git fsck --unreachable") && message.contains("commondir"),
        "the error names the command and Git's own complaint: {message}"
    );
    let site = EffectSiteId::Object(ObjectSite::CandidateCommitTree);
    let target = ResidueTarget::new(&fixture.base).at(&path);
    assert!(
        observed_residue_elements(site, &target).is_err(),
        "the residue classifier passes the failure on rather than certifying no residue"
    );

    fs::write(admin.join("commondir"), b"../..\n").expect("repair the torn commondir");
    assert!(
        unreachable_objects(&fixture.base)
            .expect("fsck over a whole store again")
            .contains(&object)
    );
}

/// P-1 (§4.6): three managers of one run, three fixed incarnations, leave
/// instances of shared and of distinct slots — with intents; intentless,
/// recreated by `git worktree add` at a dead tag; and registration-only, the
/// checkout removed. After each resume's walk the census, the intents
/// included, lists only the resuming incarnation's instances; after
/// finalization it lists none, and the execution root is removed.
///
/// Each resume recreates the open generation through the production path,
/// `T-DISPATCH`'s `verify_or_recreate`, as recovery does, and reclaims every
/// other slot as the walks do. A resume simulated by the walks' reclaim of
/// the open generation's slot hid that the production path kept every
/// earlier incarnation's intent of it, and a census without the intents
/// could not see them (the follow-up C record, §6.10).
#[test]
fn p1_after_every_walk_only_the_current_incarnations_instances_remain() {
    use crate::engine::topology::dispatch::{OpenGeneration, Reuse, task_slot, verify_or_recreate};
    use crate::engine::topology::seams::NoTopologyHooks;
    use crate::topology::events::CommitSha;

    let fixture = Fixture::created("p1-three-incarnations");
    let first = &fixture.manager;
    let second = of_incarnation(&fixture, "inc-2");
    let third = of_incarnation(&fixture, "inc-3");
    let open = OpenGeneration {
        key: TaskKey(0),
        generation: GenerationId(1),
        base: CommitSha(fixture.head.clone()),
        slot: task_slot(TaskKey(0), GenerationId(1)),
        source: None,
    };
    let alpha = open.slot.clone();
    let beta = fixture.task("beta", 1);
    let staging = Slot::Staging { sequence: 2 };
    let snapshot = Slot::Snapshot {
        name: SnapshotName::integration(3),
    };

    // The first incarnation: alpha and a snapshot with intents, beta's late
    // add with none, and a staging registration whose checkout is gone.
    add_tracked(&fixture, first, &alpha);
    add_tracked(&fixture, first, &snapshot);
    late_add(&fixture, &first.slot_path(&beta));
    late_add(&fixture, &first.slot_path(&staging));
    fs::remove_dir_all(first.slot_path(&staging))
        .expect("the checkout goes, the registration stays");

    // Each resume walks every slot `intents()` reports — every other slot
    // reclaimed, then the open generation alpha recreated as its own through
    // the production path — and the census then holds its own instances only.
    let resume = |manager: &WorkspaceManager, when: &str| {
        for slot in manager.intents().expect("intents") {
            if slot != alpha {
                reclaim_slot(manager, &slot).expect("the walk reclaims the slot");
            }
        }
        assert_eq!(
            verify_or_recreate(
                manager,
                &mut NoTopologyHooks::new(),
                &open,
                &open.quiescence()
            )
            .expect("the open generation, recreated as this incarnation's"),
            Reuse::Recreated {
                failure: VerifyFailure::NotRegistered
            },
            "{when}: a fresh incarnation has no instance of its own to reuse"
        );
        assert_only_own_instances(manager, when);
    };
    resume(&second, "after the second incarnation's walk");
    // The second leaves more for the third: an intentless late add of its own
    // snapshot slot and a registration-only staging slot.
    late_add(&fixture, &second.slot_path(&snapshot));
    late_add(&fixture, &second.slot_path(&staging));
    fs::remove_dir_all(second.slot_path(&staging))
        .expect("the checkout goes, the registration stays");
    resume(&third, "after the third incarnation's walk");

    for keep in [
        tasks_only as fn(&Slot) -> bool,
        snapshots_only,
        |slot: &Slot| matches!(slot, Slot::Staging { .. }),
    ] {
        scrub_kind(&third, &mut NoHooks, keep).expect("the finalizer's scrub");
    }
    third
        .remove_staging_leftovers(&mut NoHooks)
        .expect("the finalizer's staging leftovers");
    assert!(
        third
            .remove_execution_root(&mut NoHooks, RootRemoval::AtFinalization)
            .expect("finalization's last step"),
        "the execution root is removed"
    );
    let (entries, registered, intents) = instance_census(&third);
    assert!(
        entries.is_empty() && registered.is_empty() && intents.is_empty(),
        "after finalization the census lists nothing: {entries:?} / {registered:?} / \
         {intents:?}"
    );
}

/// T-CFG1 (§5.3): under the user's `worktree.useRelativePaths=true`, an
/// engine add leaves the common config byte for byte as it was; Git 2.48 and
/// later would otherwise set `extensions.relativeWorktrees` there, which Gits
/// older than 2.48 refuse. Run where Git is 2.48 or later; older Gits ignore
/// the key, so there it says so and asserts nothing.
#[test]
fn t_cfg1_an_engine_add_leaves_the_common_config_as_it_was_under_relative_paths() {
    let version = git_version();
    if version < (2, 48) {
        eprintln!("t_cfg1: git {version:?} predates worktree.useRelativePaths; nothing to assert");
        return;
    }
    let fixture = Fixture::created("relative-paths-config");
    git(
        &fixture.base,
        &["config", "worktree.useRelativePaths", "true"],
    );
    let config = fixture.manager.common_git_dir().join("config");
    let before = fs::read(&config).expect("the common config");
    fixture.add_task(&mut NoHooks, "alpha", 1);
    assert_eq!(
        String::from_utf8_lossy(&fs::read(&config).expect("the common config")),
        String::from_utf8_lossy(&before),
        "the engine's add changed the repository's format"
    );
}

/// P-2's helper: a dead incarnation in a process of its own. It adopts the
/// parent's fixture, derives its manager under the incarnation the parent
/// names, writes the slot's intent and dies inside the add at the phase the
/// parent names, by `std::process::abort` (`Injection::Kill`), as the frozen
/// recovery tests' children die at theirs.
#[test]
#[ignore = "subprocess helper"]
fn instance_kill_child() {
    let (Some(root), Some(incarnation), Some(phase), Some(kind)) = (
        std::env::var_os(INSTANCE_KILL_ROOT),
        std::env::var(INSTANCE_KILL_INCARNATION).ok(),
        std::env::var(INSTANCE_KILL_PHASE).ok(),
        std::env::var(INSTANCE_KILL_SLOT).ok(),
    ) else {
        return;
    };
    let fixture = Fixture::adopt(PathBuf::from(root));
    let manager = of_incarnation(&fixture, &incarnation);
    let slot = match kind.as_str() {
        "task" => fixture.task("alpha", 1),
        _ => Slot::Snapshot {
            name: SnapshotName::integration(7),
        },
    };
    let head = fixture.head.clone();
    // The parent owns the tree; this process dies without its destructor.
    std::mem::forget(fixture);

    struct KillAt(HookPhase);
    impl EffectHooks for KillAt {
        fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
            if matches!(
                site,
                EffectSiteId::Worktree(WorktreeSite::Add)
                    | EffectSiteId::Snapshot(SnapshotSite::Add)
            ) && phase == self.0
            {
                Injection::Kill
            } else {
                Injection::Proceed
            }
        }

        fn refusal_cause(&self) -> Option<String> {
            None
        }
    }
    let at = if phase == "before" {
        HookPhase::Before
    } else {
        HookPhase::After
    };
    manager
        .write_intent(&mut NoHooks, &slot)
        .expect("the dead incarnation's intent");
    let _ = manager.add_worktree(&mut KillAt(at), &slot, &head);
    panic!("the add's funnel returned past the kill armed at its {phase} phase");
}

/// P-3's helper: the dead incarnation, in a process whose `PATH` starts with
/// a `git` stub that holds the first `worktree add` before the real Git runs,
/// until the parent releases it. The incarnation writes its intent and calls
/// the production add; the add's Git runs late, after the successor's walk.
#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn late_add_child() {
    let (Some(root), Some(_hold)) = (
        std::env::var_os(LATE_ADD_ROOT),
        std::env::var_os(LATE_ADD_HOLD),
    ) else {
        return;
    };
    let fixture = Fixture::adopt(PathBuf::from(root));
    let dead = of_incarnation(&fixture, "inc-0");
    let slot = fixture.task("alpha", 1);
    let head = fixture.head.clone();
    std::mem::forget(fixture);
    dead.write_intent(&mut NoHooks, &slot)
        .expect("the dead incarnation's intent");
    match dead.add_worktree(&mut NoHooks, &slot, &head) {
        Ok(path) => println!("late add: added {}", path.display()),
        Err(error) => println!("late add: refused: {error}"),
    }
}

/// §4.5 on Windows: an open handle blocks a deletion there, so an earlier
/// incarnation's instance a process still holds open refuses the reclaim
/// after the removal's whole retry budget, resumably, and nothing retains
/// it; once the handle closes, the next reclaim converges.
#[cfg(windows)]
#[test]
fn an_earlier_instance_held_open_refuses_the_reclaim_until_its_handle_closes() {
    use std::os::windows::fs::OpenOptionsExt as _;

    use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

    let fixture = Fixture::created("instance-held-open");
    let earlier = of_incarnation(&fixture, "inc-0");
    let slot = fixture.task("alpha", 1);
    let tracked = add_tracked(&fixture, &earlier, &slot);
    let handle = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(tracked.checkout.join("a.txt"))
        .expect("hold a file of the earlier instance open, deletion not shared");
    let error = fixture
        .manager
        .remove_worktree(&mut NoHooks, &slot)
        .expect_err("an earlier instance held open refuses the reclaim");
    assert!(
        matches!(
            &error,
            UpstrokeError::Filesystem {
                operation: "remove",
                ..
            }
        ),
        "the refusal is the removal's own: {error}"
    );
    assert!(
        tracked.intent.exists(),
        "its intent stays for the next reclaim"
    );
    drop(handle);
    reclaim_slot(&fixture.manager, &slot).expect("once the handle closes, the reclaim converges");
    assert!(!tracked.checkout.exists() && !tracked.admin.exists());
    assert!(fixture.manager.intents().expect("intents").is_empty());
}

// ---------------------------------------------------------------------------
// The external-prune follow-up (F): closure 1 at the manager — its reader,
// placement 1's error arm, answer arm and write-tree pre-check, and C1-CLS —
// and closure 3, each red at C `66e8a393` where the defect lives
// (`PR329-AN-EXTERNAL-PRUNE-DELETES-AN-ENGINE-WORKTREES-REGISTRATION`).
// ---------------------------------------------------------------------------

/// A prune that no engine process started, deleting the whole entry of the
/// checkout at `checkout` the way #329's d9 witnesses do: its `.git` set aside,
/// `git worktree prune --expire=now` from the base, and the `.git` put back.
/// When the entry was the store's last, Git removes the store too.
fn prune_entry_of(fixture: &Fixture, checkout: &Path) {
    let pointer = checkout.join(".git");
    let aside = checkout.join(".git-set-aside");
    fs::rename(&pointer, &aside).expect("set the checkout's .git aside");
    git(&fixture.base, &["worktree", "prune", "--expire=now"]);
    fs::rename(&aside, &pointer).expect("put the checkout's .git back");
}

/// T-C1-CLS-MGR's construction, W-CLS-GIT's (the design's executed E4
/// `md_empty_head`) at the manager: the candidate changes `a.txt` on `seed`, the
/// integration head is a commit of the empty tree on `seed`, the staging slot is
/// added at the head and the proposal pick stops on a modify/delete conflict.
/// Returns the staging slot, its checkout, its registration entry, the head and
/// the picked candidate.
fn a_conflicted_staging_pick_on_an_empty_head(
    fixture: &Fixture,
) -> (Slot, PathBuf, PathBuf, String, String) {
    let base = &fixture.base;
    git(base, &["checkout", "-q", "-b", "candidate", &fixture.seed]);
    fs::write(base.join("a.txt"), "changed\n").expect("the candidate's change");
    git(
        base,
        &["commit", "-q", "-am", "the candidate changes a.txt"],
    );
    let candidate = git(base, &["rev-parse", "HEAD"]);
    git(base, &["checkout", "-q", "main"]);
    let empty = git(base, &["hash-object", "-t", "tree", "-w", "/dev/null"]);
    let head = git(
        base,
        &[
            "commit-tree",
            &empty,
            "-p",
            &fixture.seed,
            "-m",
            "the head deletes every file",
        ],
    );
    let staging = Slot::Staging { sequence: 1 };
    fixture
        .manager
        .write_intent(&mut NoHooks, &staging)
        .expect("the staging intent");
    let checkout = fixture
        .manager
        .add_worktree(&mut NoHooks, &staging, &head)
        .expect("the staging worktree at the empty head");
    fixture
        .manager
        .proposal_cherry_pick(&mut NoHooks, &staging, &candidate)
        .expect_err("the pick stops on the modify/delete conflict");
    let entry = super::fixture::registration_of(&fixture.manager, &checkout);
    (staging, checkout, entry, head, candidate)
}

/// T-C1-CLS-MGR (FUF-R1-1): with the staging entry's `index` deleted after the
/// pick, Git reads an empty index, and the modify/delete conflict on an empty
/// head reads as the empty pick. At C the classification answers
/// `Ok(ProposalState::Empty)`; under F it is a registry refusal naming the
/// staging checkout and `index`, and the classification wrote no index.
#[test]
fn a_staging_conflict_read_through_a_deleted_index_is_refused_not_classified_as_an_empty_pick() {
    let fixture = Fixture::created("f-cls-index");
    let (staging, checkout, entry, head, picked) =
        a_conflicted_staging_pick_on_an_empty_head(&fixture);
    fs::remove_file(entry.join("index")).expect("a prune deletes the staging entry's index");
    let outcome = refused_naming(
        fixture.manager.proposal_state(&staging, &head, &picked),
        &[&checkout.display().to_string(), "index"],
    );
    report_cases(&[("index deleted after the pick".to_owned(), outcome)]);
    assert!(
        !entry.join("index").exists(),
        "the classification wrote no index"
    );
}

/// T-C1-CLS-MGR, `gitdir` deleted: Git still reads the conflict genuinely
/// (E4), so at C the classification answers `Conflict`; under F the check finds
/// the registration not whole and refuses it — the liveness cost the design
/// pins (§9.2).
#[test]
fn a_staging_conflict_read_with_its_gitdir_deleted_is_refused_though_git_reads_it_genuinely() {
    let fixture = Fixture::created("f-cls-gitdir");
    let (staging, _, entry, head, picked) = a_conflicted_staging_pick_on_an_empty_head(&fixture);
    fs::remove_file(entry.join("gitdir")).expect("a prune deletes the staging entry's gitdir");
    let outcome = refused_naming(
        fixture.manager.proposal_state(&staging, &head, &picked),
        &["gitdir"],
    );
    report_cases(&[("gitdir deleted after the pick".to_owned(), outcome)]);
}

/// T-C1-CLS-MGR, `HEAD` deleted: the classification's first read fails, which
/// at C is a Git error and under F a registry refusal naming `HEAD`.
#[test]
fn a_staging_classification_whose_head_is_deleted_is_a_registry_refusal_not_a_git_error() {
    let fixture = Fixture::created("f-cls-head");
    let (staging, _, entry, head, picked) = a_conflicted_staging_pick_on_an_empty_head(&fixture);
    fs::remove_file(entry.join("HEAD")).expect("a prune deletes the staging entry's HEAD");
    let outcome = refused_naming(
        fixture.manager.proposal_state(&staging, &head, &picked),
        &["HEAD"],
    );
    report_cases(&[("HEAD deleted after the pick".to_owned(), outcome)]);
}

/// T-C1-P1-DIFF: `candidate_diff` in a slot whose entry was pruned whole (the
/// store kept by another registration, and the store gone with it), or that
/// lost `HEAD` or `commondir`, fails in Git; at C that is `UpstrokeError::Git`,
/// which the verification settles as an outage, and under F a registry refusal
/// naming what the check found missing.
#[test]
fn a_candidate_diff_in_a_slot_whose_registration_is_not_whole_is_a_registry_refusal() {
    let mut cases = Vec::new();
    {
        let fixture = Fixture::created("f-diff-pruned-store-kept");
        let _keeper = fixture.add_task(&mut NoHooks, "keeper", 1);
        let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
        let checkout = fixture.manager.slot_path(&slot);
        prune_entry_of(&fixture, &checkout);
        assert!(
            fixture.manager.common_git_dir().join("worktrees").is_dir(),
            "the keeper keeps the store"
        );
        let outcome = refused_naming(
            fixture
                .manager
                .candidate_diff(&slot, &fixture.seed, &fixture.head),
            &["gitdir"],
        );
        cases.push(("pruned whole, the store kept".to_owned(), outcome));
    }
    {
        let fixture = Fixture::created("f-diff-pruned-store-gone");
        let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
        let checkout = fixture.manager.slot_path(&slot);
        prune_entry_of(&fixture, &checkout);
        assert!(
            !fixture.manager.common_git_dir().join("worktrees").exists(),
            "the last entry's prune took the store"
        );
        let outcome = refused_naming(
            fixture
                .manager
                .candidate_diff(&slot, &fixture.seed, &fixture.head),
            &["worktrees"],
        );
        cases.push(("pruned whole, the store gone".to_owned(), outcome));
    }
    for name in ["HEAD", "commondir"] {
        let fixture = Fixture::created(&format!("f-diff-{name}"));
        let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
        let checkout = fixture.manager.slot_path(&slot);
        let entry = super::fixture::registration_of(&fixture.manager, &checkout);
        fs::remove_file(entry.join(name)).expect("remove one name");
        let outcome = refused_naming(
            fixture
                .manager
                .candidate_diff(&slot, &fixture.seed, &fixture.head),
            &[name],
        );
        cases.push((format!("{name} removed"), outcome));
    }
    report_cases(&cases);
}

/// Each of the four methods that take object IDs asks Git for the storage format first. When that
/// question fails, a method answers with a registry refusal in a slot whose entry was pruned, and
/// with the question's own Git error in a slot whose registration is whole.
#[cfg(unix)]
#[test]
fn a_failing_format_question_in_a_slot_whose_registration_is_not_whole_is_a_registry_refusal() {
    super::fixture::assert_passes_with_a_failing_format_question(
        "workspace_manager::tests::format_question_child",
        WITNESS_BOUND,
    );
}

/// The child of
/// [`a_failing_format_question_in_a_slot_whose_registration_is_not_whole_is_a_registry_refusal`].
#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn format_question_child() {
    const QUESTION: &str = "--show-object-format=storage";
    let Some(fails) = std::env::var_os(super::fixture::FORMAT_QUESTION_FAILS) else {
        return;
    };
    let fixture = Fixture::created("format-question");
    let whole = fixture.add_task(&mut NoHooks, "whole", 1);
    let pruned = fixture.add_task(&mut NoHooks, "pruned", 1);
    prune_entry_of(&fixture, &fixture.manager.slot_path(&pruned));
    write_file(Path::new(&fails), b"");
    let (manager, id) = (&fixture.manager, fixture.seed.as_str());
    let answers = |slot: &Slot| {
        [
            ("changed_paths", manager.changed_paths(slot, id).map(drop)),
            (
                "candidate_diff",
                manager.candidate_diff(slot, id, id).map(drop),
            ),
            (
                "proposal_cherry_pick",
                manager
                    .proposal_cherry_pick(&mut NoHooks, slot, id)
                    .map(drop),
            ),
            (
                "repair_materialize",
                manager.repair_materialize(&mut NoHooks, slot, id).map(drop),
            ),
        ]
    };
    let mut cases = Vec::new();
    for (method, answer) in answers(&pruned) {
        let outcome = refused_naming(answer, &[QUESTION, "gitdir"]);
        cases.push((format!("{method}, entry pruned"), outcome));
    }
    for (method, answer) in answers(&whole) {
        let outcome = match answer {
            Err(UpstrokeError::Git { message }) if message.contains(QUESTION) => Ok(()),
            other => Err(format!("expected the question's Git error, got {other:?}")),
        };
        cases.push((format!("{method}, registration whole"), outcome));
    }
    report_cases(&cases);
}

/// T-C1-P1-OWNERR (M-C1b's witness): a materialization whose source is no
/// object, in a slot whose `gitdir` alone is removed. `read-tree` and
/// `diff-files` succeed and the pick, run through `git` rather than `git_ok`,
/// fails without unmerged entries (E5 `mc1b_own_error`), so the only Git error
/// is the one `repair_materialize` constructs itself: at C it is returned as
/// `UpstrokeError::Git`; under F the error arm, applied to the function's own
/// error as it returns, refuses it.
#[test]
fn a_materializations_own_git_error_in_a_slot_whose_gitdir_is_gone_is_a_registry_refusal() {
    let fixture = Fixture::created("f-ownerr-gitdir");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let checkout = fixture.manager.slot_path(&slot);
    let entry = super::fixture::registration_of(&fixture.manager, &checkout);
    fs::remove_file(entry.join("gitdir")).expect("a prune deletes gitdir alone");
    let outcome = refused_naming(
        fixture.manager.repair_materialize(
            &mut NoHooks,
            &slot,
            "0123456789abcdef0123456789abcdef01234567",
        ),
        &["left no unmerged entry", "gitdir"],
    );
    report_cases(&[("the pick's source is no object".to_owned(), outcome)]);
}

/// T-C1-P1-CLASSIFIED (control; M-C1c's witness, with #329's T16): a populated
/// destination at `add_snapshot` is Git state before `git worktree add` runs,
/// at C and under F: placement 1 is not applied to the adds, whose answers are
/// #329's access's.
#[test]
fn a_populated_snapshot_destination_stays_git_state_and_is_not_read_as_a_registration() {
    let fixture = Fixture::created("f-classified-snapshot");
    let name = SnapshotName::gates(0, 1, 1);
    let slot = Slot::Snapshot { name: name.clone() };
    let destination = fixture.manager.slot_path(&slot);
    fs::create_dir_all(&destination).expect("the destination");
    fs::write(destination.join("leftover"), b"x\n").expect("an entry in it");
    match fixture.manager.add_snapshot(
        &mut NoHooks,
        &name,
        &SnapshotInput::Commit(oid(&fixture.head)),
    ) {
        Err(UpstrokeError::Git { message }) => {
            assert!(
                message.contains("`git worktree add` did not run"),
                "{message}"
            );
        }
        other => panic!("Git state, as #329's access answers it: {other:?}"),
    }
    assert!(destination.join("leftover").exists(), "the entry is kept");
}

/// A commit on `parent` whose `a.txt` holds `text`, made in the base.
fn commit_changing_a(fixture: &Fixture, parent: &str, text: &str, branch: &str) -> String {
    let base = &fixture.base;
    git(base, &["checkout", "-q", "-b", branch, parent]);
    fs::write(base.join("a.txt"), text).expect("change a.txt");
    git(base, &["commit", "-q", "-am", branch]);
    let commit = git(base, &["rev-parse", "HEAD"]);
    git(base, &["checkout", "-q", "main"]);
    commit
}

/// T-C1-ANS-MATERIALIZE (a): a repair's materialization that conflicts as
/// expected, in a slot whose `gitdir` alone is removed, reads the conflict
/// genuinely (E5): at C `Materialized::Conflict`; under F the observation is
/// not used, and the materialization is a registry refusal.
#[test]
fn a_materialization_observed_with_its_gitdir_deleted_is_a_registry_refusal() {
    let fixture = Fixture::created("f-materialize-gitdir");
    let ours = commit_changing_a(&fixture, &fixture.seed, "ours\n", "ours");
    let theirs = commit_changing_a(&fixture, &fixture.seed, "theirs\n", "theirs");
    let (slot, _, entry) = task_slot_at(&fixture, "alpha", &ours);
    fs::remove_file(entry.join("gitdir")).expect("a prune deletes gitdir alone");
    let outcome = refused_naming(
        fixture
            .manager
            .repair_materialize(&mut NoHooks, &slot, &theirs),
        &["materialization", "gitdir"],
    );
    report_cases(&[("a conflicting pick, gitdir deleted".to_owned(), outcome)]);
}

/// T-C1-ANS-MATERIALIZE (b) and (c): the materialization's observation is
/// returned only while the registration is whole. The engine's suite has no
/// seam between the pick and the observation inside the funnel, so the slot's
/// `index` is removed at the funnel's `After` phase, after the observation's
/// reads and before the answer is returned: at C the function returns its
/// observation (`Empty` for an already-present change, `Clean` for a change
/// that applies onto an empty head) with the registration not whole; under F it
/// is a registry refusal naming `index`. (E5 executed the misread itself: read
/// through the deleted index the two answers swap.)
#[test]
fn a_materializations_observation_returned_after_its_index_is_deleted_is_a_registry_refusal() {
    let mut cases = Vec::new();
    {
        let fixture = Fixture::created("f-materialize-present");
        let (slot, _, entry) = task_slot_at(&fixture, "alpha", &fixture.side.clone());
        let index = entry.join("index");
        let mut hooks = AtPhase::new(
            EffectSiteId::Object(ObjectSite::RepairMaterialize),
            HookPhase::After,
            || fs::remove_file(&index).expect("delete the index after the observation"),
        );
        let outcome = refused_naming(
            fixture
                .manager
                .repair_materialize(&mut hooks, &slot, &fixture.side),
            &["index"],
        );
        cases.push(("(b) the change already present".to_owned(), outcome));
    }
    {
        let fixture = Fixture::created("f-materialize-empty-head");
        let empty = git(
            &fixture.base,
            &["hash-object", "-t", "tree", "-w", "/dev/null"],
        );
        let head = git(
            &fixture.base,
            &[
                "commit-tree",
                &empty,
                "-p",
                &fixture.seed,
                "-m",
                "an empty head",
            ],
        );
        let (slot, _, entry) = task_slot_at(&fixture, "alpha", &head);
        let index = entry.join("index");
        let mut hooks = AtPhase::new(
            EffectSiteId::Object(ObjectSite::RepairMaterialize),
            HookPhase::After,
            || fs::remove_file(&index).expect("delete the index after the observation"),
        );
        let outcome = refused_naming(
            fixture
                .manager
                .repair_materialize(&mut hooks, &slot, &fixture.side),
            &["index"],
        );
        cases.push((
            "(c) a change that applies onto an empty head".to_owned(),
            outcome,
        ));
    }
    report_cases(&cases);
}

/// T-C1-ANS-CAPTURE, the unresolved read: a repair whose worker leaves the
/// conflict unresolved, the slot's `index` removed before the capture. Git
/// reads an empty index and answers no unmerged entry: at C
/// `unresolved_conflicts` answers `[]`, hiding the conflict; under F it is a
/// registry refusal.
#[test]
fn an_unresolved_conflict_read_through_a_deleted_index_is_refused_not_hidden() {
    let fixture = Fixture::created("f-capture-unresolved");
    let (slot, _, entry) = a_conflicted_repair_slot(&fixture);
    assert_eq!(
        fixture
            .manager
            .unresolved_conflicts(&slot)
            .expect("the read, whole"),
        vec!["a.txt".to_owned()],
        "the control: the conflict is read while the registration is whole"
    );
    fs::remove_file(entry.join("index")).expect("a prune deletes the index");
    let outcome = refused_naming(
        fixture.manager.unresolved_conflicts(&slot),
        &["unresolved conflicts", "index"],
    );
    report_cases(&[("index deleted before the capture".to_owned(), outcome)]);
}

/// T-C1-ANS-CAPTURE, the resolved read: a retained retry whose earlier capture
/// resolved `a.txt`, its `index` removed. The resolve-undo record is in the
/// index, so Git reads none: at C `resolved_conflicts` answers `[]` and a
/// revised declaration would go unread; under F it is a registry refusal.
#[test]
fn a_resolved_conflict_read_through_a_deleted_index_is_refused_not_forgotten() {
    let fixture = Fixture::created("f-capture-resolved");
    let (slot, checkout, entry) = a_conflicted_repair_slot(&fixture);
    fs::write(checkout.join("a.txt"), "resolved\n").expect("the worker's resolution");
    git(&checkout, &["add", "--", "a.txt"]);
    assert_eq!(
        fixture
            .manager
            .resolved_conflicts(&slot)
            .expect("the read, whole"),
        vec!["a.txt".to_owned()],
        "the control: the earlier resolution is read while the registration is whole"
    );
    fs::remove_file(entry.join("index")).expect("a prune deletes the index");
    let outcome = refused_naming(
        fixture.manager.resolved_conflicts(&slot),
        &["resolved conflicts", "index"],
    );
    report_cases(&[(
        "index deleted before the retry's capture".to_owned(),
        outcome,
    )]);
}

/// A task slot at a commit on `head` that tracks the resolution manifest's
/// name, with its checkout and registration entry.
fn a_slot_whose_repository_tracks_the_manifest(fixture: &Fixture) -> (Slot, PathBuf, PathBuf) {
    let base = &fixture.base;
    fs::write(base.join(RESOLUTION_MANIFEST), "resolved a.txt\n").expect("the repository's file");
    git(base, &["add", "--", RESOLUTION_MANIFEST]);
    git(
        base,
        &["commit", "-q", "-m", "the repository tracks the name"],
    );
    let tracking = git(base, &["rev-parse", "HEAD"]);
    task_slot_at(fixture, "alpha", &tracking)
}

/// T-C1-ANS-CAPTURE, the manifest's name: a repository that tracks
/// `.upstroke-resolved`, the slot's `index` removed before
/// `resolution_manifest`. Git reads an empty index, and the repository's file
/// reads as the worker's untracked manifest: at C its bytes are read as
/// declarations; under F the read is a registry refusal.
#[test]
fn a_tracked_manifest_name_read_through_a_deleted_index_is_refused_not_read_as_declarations() {
    let fixture = Fixture::created("f-capture-manifest");
    let (slot, _, entry) = a_slot_whose_repository_tracks_the_manifest(&fixture);
    match fixture.manager.resolution_manifest(&slot) {
        Err(UpstrokeError::Refused { message }) => {
            assert!(message.contains("tracks"), "{message}");
        }
        other => panic!("the control: a tracked name is refused, not read: {other:?}"),
    }
    fs::remove_file(entry.join("index")).expect("a prune deletes the index");
    let outcome = refused_naming(
        fixture.manager.resolution_manifest(&slot),
        &["resolution manifest's name", "index"],
    );
    report_cases(&[("index deleted before the manifest read".to_owned(), outcome)]);
}

/// T-C1-ANS-CAPTURE, the stage: the same repository, the slot's `index`
/// removed before `candidate_stage`. At C the stage reads the repository's
/// file as the worker's manifest, excludes it from `add -A` and removes it, so
/// the candidate deletes it; under F the stage refuses before it writes, and
/// the file is kept.
#[test]
fn a_stage_over_a_tracked_manifest_name_and_a_deleted_index_is_refused_and_keeps_the_file() {
    let fixture = Fixture::created("f-capture-stage");
    let (slot, checkout, entry) = a_slot_whose_repository_tracks_the_manifest(&fixture);
    fs::remove_file(entry.join("index")).expect("a prune deletes the index");
    let outcome = refused_naming(
        fixture.manager.candidate_stage(&mut NoHooks, &slot, &[]),
        &["resolution manifest's name", "index"],
    );
    let kept = checkout.join(RESOLUTION_MANIFEST).is_file();
    report_cases(&[
        ("index deleted before the stage".to_owned(), outcome),
        (
            "the repository's file is kept".to_owned(),
            if kept {
                Ok(())
            } else {
                Err("the stage removed the repository's file".to_owned())
            },
        ),
    ]);
}

/// T-C1-WT: the capture's `add -A` done, then the slot's `index` removed at the
/// `Before` phase of `Object.CandidateWriteTree`. `write-tree` writes the empty
/// tree and the index again (E5), so at C the capture's tree is the empty tree;
/// under F the check before the write refuses.
#[test]
fn a_write_tree_over_a_deleted_index_is_refused_before_it_writes_the_empty_tree() {
    let fixture = Fixture::created("f-write-tree");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let checkout = fixture.manager.slot_path(&slot);
    let entry = super::fixture::registration_of(&fixture.manager, &checkout);
    fs::write(checkout.join("d.txt"), "the worker's file\n").expect("the worker's file");
    fixture
        .manager
        .candidate_stage(&mut NoHooks, &slot, &[])
        .expect("the capture's add -A");
    let index = entry.join("index");
    let mut hooks = AtPhase::new(
        EffectSiteId::Object(ObjectSite::CandidateWriteTree),
        HookPhase::Before,
        || fs::remove_file(&index).expect("a prune deletes the index"),
    );
    let outcome = refused_naming(
        fixture.manager.candidate_write_tree(&mut hooks, &slot),
        &["write-tree", "index"],
    );
    report_cases(&[("index deleted before the write".to_owned(), outcome)]);
}

/// T-C1-WT's control: with the registration whole the capture's tree is the
/// worktree's true tree, holding the worker's file, at C and under F.
#[test]
fn a_write_tree_in_a_whole_registration_writes_the_true_tree() {
    let fixture = Fixture::created("f-write-tree-whole");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let checkout = fixture.manager.slot_path(&slot);
    fs::write(checkout.join("d.txt"), "the worker's file\n").expect("the worker's file");
    fixture
        .manager
        .candidate_stage(&mut NoHooks, &slot, &[])
        .expect("the capture's add -A");
    let tree = fixture
        .manager
        .candidate_write_tree(&mut NoHooks, &slot)
        .expect("the tree");
    let listed = git(&fixture.base, &["ls-tree", "--name-only", &tree]);
    assert!(listed.lines().any(|name| name == "d.txt"), "{listed}");
}

/// T-C1-ANS-PROMO, at the manager: the promotion's path read of a slot whose
/// `index` is deleted. Git reads an empty index, and the base's paths read as
/// deletions while the worker's addition is lost: at C `changed_paths` answers
/// that set; under F it is a registry refusal. The run-level form is in
/// `coordinator::tests`.
#[test]
fn a_promotions_path_read_through_a_deleted_index_is_refused_not_recorded_as_deletions() {
    let fixture = Fixture::created("f-promotion-paths");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let checkout = fixture.manager.slot_path(&slot);
    let entry = super::fixture::registration_of(&fixture.manager, &checkout);
    fs::write(checkout.join("d.txt"), "the worker's file\n").expect("the worker's file");
    fixture
        .manager
        .candidate_stage(&mut NoHooks, &slot, &[])
        .expect("the capture's add -A");
    let whole = fixture
        .manager
        .changed_paths(&slot, &fixture.head)
        .expect("the read, whole");
    assert!(format!("{whole:?}").contains("d.txt"), "{whole:?}");
    fs::remove_file(entry.join("index")).expect("a prune deletes the index");
    let outcome = refused_naming(
        fixture.manager.changed_paths(&slot, &fixture.head),
        &["changed paths", "index"],
    );
    report_cases(&[(
        "index deleted before the promotion's read".to_owned(),
        outcome,
    )]);
}

/// T-C3-CONTROLS: with the store absent, closure 3's arm binds nothing only for
/// a checkout whose `.git` names an entry of this repository's own store. A
/// target whose `.git` names another repository's store, and a populated
/// target with no `.git`, keep the scan's I/O failure, which the tolerant
/// access refuses at its deadline; an empty directory and an absent target
/// converge as they did. The same at C and under F.
#[test]
fn a_removal_with_no_store_refuses_every_target_that_names_no_entry_of_its_own_store() {
    let fixture = Fixture::created("f-closure3-controls");
    let store = fixture.manager.common_git_dir().join("worktrees");
    let _ = fs::remove_dir(&store);
    let other = fixture.root.join("other-store");
    let shapes: [(&str, Option<String>, bool); 4] = [
        (
            "another repository's store",
            Some(format!(
                "gitdir: {}\n",
                as_git_writes_it(&other.join(".git").join("worktrees").join("kalpha-g1"))
            )),
            false,
        ),
        ("no .git", None, false),
        ("an empty directory", None, true),
        ("absent", None, true),
    ];
    let mut cases = Vec::new();
    for (generation, (label, pointer, converges)) in (1_u32..).zip(shapes) {
        let slot = fixture.task("control", generation);
        fixture
            .manager
            .write_intent(&mut NoHooks, &slot)
            .expect("the intent");
        let target = fixture.manager.slot_path(&slot);
        match (label, &pointer) {
            ("absent", _) => {}
            ("an empty directory", _) => fs::create_dir_all(&target).expect("an empty directory"),
            (_, Some(pointer)) => {
                fs::create_dir_all(&target).expect("a populated target");
                fs::write(target.join(".git"), pointer).expect("its .git");
            }
            (_, None) => {
                fs::create_dir_all(&target).expect("a populated target");
                fs::write(target.join("file.txt"), "x\n").expect("a file, no .git");
            }
        }
        let removed = fixture.manager.remove_worktree(&mut NoHooks, &slot);
        let outcome = match (removed, converges) {
            (Ok(()), true) if !target.exists() => Ok(()),
            (Err(UpstrokeError::RegistryRefused { message }), false)
                if target.exists() && message.contains("failed to read") =>
            {
                Ok(())
            }
            (other, _) => Err(format!(
                "{other:?}, the target present: {}",
                target.exists()
            )),
        };
        cases.push((label.to_owned(), outcome));
    }
    report_cases(&cases);
}

/// T-C3-SEQ, the witness `PR5-RD-003-A-PRUNE-STRANDS-A-CHECKOUT-WHOSE-GITDIR-IS-GONE`'s
/// file asks for: its own sequence, run to the state its step 3 refused in. A
/// healthy `alpha`, and a `charlie` whose registration has lost its `gitdir`.
/// Since #329 no engine removal prunes, so a prune that no engine process starts
/// deletes `charlie`'s entry, and `alpha`'s removal, the store's last
/// registration, takes the emptied store, where #308's prune took both. With
/// `charlie`'s `.git` naming its deleted entry, both of `charlie`'s removals
/// converge, through closure 3's arm and then over the absent target. At C both
/// refuse with the checkout kept, as the file's executed sequence recorded. The
/// control runs the same sequence with that `.git` naming another repository's
/// store (case 3): both removals refuse and the checkout's bytes stay as they
/// were, the same at C and under F.
#[test]
fn a_checkout_whose_gitdir_is_gone_converges_twice_once_a_prune_has_emptied_the_store() {
    let shapes = [
        ("its own store", "f-closure3-sequence", true),
        (
            "another repository's store",
            "f-closure3-sequence-control",
            false,
        ),
    ];
    let mut cases = Vec::new();
    for (label, tag, own_store) in shapes {
        let fixture = Fixture::created(tag);
        let alpha = fixture.add_task(&mut NoHooks, "alpha", 1);
        let charlie = fixture.add_task(&mut NoHooks, "charlie", 1);
        let alpha_path = fixture.manager.slot_path(&alpha);
        let charlie_path = fixture.manager.slot_path(&charlie);
        let charlie_admin = fixture
            .manager
            .revalidate_removal(&charlie_path)
            .expect("admin dir")
            .expect("registered");
        fs::remove_file(charlie_admin.join("gitdir"))
            .expect("charlie's registration loses its gitdir");
        let store = fixture.manager.common_git_dir().join("worktrees");
        git(&fixture.base, &["worktree", "prune", "--expire=now"]);
        assert!(
            !charlie_admin.exists() && store.is_dir(),
            "{label}: a prune that no engine process starts deletes charlie's entry, not alpha's"
        );
        fixture
            .manager
            .remove_worktree(&mut NoHooks, &alpha)
            .expect("alpha's removal");
        assert!(
            !alpha_path.exists() && !store.exists(),
            "{label}: alpha's removal, the store's last registration, takes the emptied store"
        );
        if !own_store {
            let name = charlie_admin.file_name().expect("an entry name");
            let other = fixture.root.join("other-store");
            let entry = other.join(".git").join("worktrees").join(name);
            fs::write(
                charlie_path.join(".git"),
                format!("gitdir: {}\n", as_git_writes_it(&entry)),
            )
            .expect("charlie's .git names another repository's store");
        }
        let before = tree_bytes(&charlie_path);
        for attempt in ["charlie's forced removal", "and its retry"] {
            let removed = fixture.manager.remove_worktree(&mut NoHooks, &charlie);
            let after = tree_bytes(&charlie_path);
            let outcome = match (removed, own_store) {
                (Ok(()), true) if after.is_empty() => Ok(()),
                (Err(UpstrokeError::RegistryRefused { message }), false)
                    if message.contains("failed to read") && after == before =>
                {
                    Ok(())
                }
                (other, _) => Err(format!(
                    "{other:?}, the checkout as it was: {}",
                    after == before
                )),
            };
            cases.push((format!("{label}: {attempt}"), outcome));
        }
        assert!(!store.exists(), "{label}: no store is made");
    }
    report_cases(&cases);
}

/// The child of
/// [`staging_and_scrub::a_linked_registry_keeps_the_managers_guarded_reads_under_the_inherited_common_dir`]:
/// one sequence, under the names its environment inherited, through the
/// manager's own API. In the sequence with nothing inherited it plants the
/// registry's link itself, after `derive` and before the slot is added.
#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn linked_registry_guarded_reads_child() {
    let Some(sequence) = std::env::var_os(F_LINKED_SEQUENCE) else {
        return;
    };
    pinned_store_and_context::assert_linked_registry_reads(&sequence);
}

// ---------------------------------------------------------------------------
// A registration store pinned at derivation (F, the integration correction)
// ---------------------------------------------------------------------------
//
// R5's start check in `derive` refuses a manager over a store linked out of the
// common directory while no `GIT_COMMON_DIR` is inherited (R-C-REGISTRY part 1),
// and fails closed over a store link it cannot resolve. Under an inherited value,
// part 2's configuration, it admits both without reading the store. Every row
// here that derives over such a link therefore derives in a pin child: a
// `LinkedChild` of this binary, on every platform, that inherits the run's
// canonical common directory as an absolute `GIT_COMMON_DIR` and makes the row's
// removals and every one of its assertions. This process makes the fixture, its
// registrations and any other repository first, inheriting nothing, plants the
// link, and owns the fixture until the child is gone. F's runs of these rows in
// one process, with nothing inherited, are its evidence at F and ENV.

/// The fixture's registration store, `<common git dir>/worktrees`, moved with
/// every registration in it to `target`, and a directory link to `target`
/// planted where it was, a symlink or on Windows a junction, so the store is a
/// link when a pin child derives its manager.
///
/// The fixture's own manager, derived over the ordinary store in this process,
/// which inherits no `GIT_COMMON_DIR`, makes the registrations before this, so
/// each is Git's own. An add through the link with no `GIT_COMMON_DIR` given
/// makes none: Git's checkout of the new work tree fails, `not a git
/// repository`, or `nonexistent object` where the link names another
/// repository's store, before any removal. After this the fixture's manager
/// names paths and does nothing else.
fn link_store_to(fixture: &Fixture, target: &Path) {
    let store = fixture.manager.common_git_dir().join("worktrees");
    fs::rename(&store, target).expect("the store moved, with its registrations, to the target");
    plant_directory_link(target, &store);
}

/// A copy of the registration entry `from` at `into`: its files byte for byte
/// and its subdirectories by name, which is everything [`snapshot`] compares.
fn copy_entry(from: &Path, into: &Path) {
    fs::create_dir_all(into).expect("the copy's directory");
    for entry in fs::read_dir(from).expect("list the entry") {
        let entry = entry.expect("an entry");
        let kind = entry.file_type().expect("its type");
        if kind.is_file() {
            fs::copy(entry.path(), into.join(entry.file_name())).expect("copy a file");
        } else if kind.is_dir() {
            fs::create_dir_all(into.join(entry.file_name())).expect("a subdirectory");
        }
    }
}

/// The child of
/// [`pinned_store_and_context::a_store_linked_before_derive_removes_only_its_bound_registrations_and_keeps_link_and_target`]:
/// the layout its parent names, over the store its parent linked. It derives
/// the manager under the inherited value, then makes everything T-PIN-1 made
/// after its derivation, in the same order, and every one of its assertions.
/// The snapshot is the one its parent's `add_snapshot` returned, rebuilt
/// from the identity the parent handed over and checked against it
/// ([`PinChild::snapshot`]), and removed through `remove_snapshot`.
#[test]
#[ignore = "linked child of the pinned-store tests"]
fn pinned_store_removals_child() {
    let handed = PinChild::handed();
    let (tag, repository) = handed.case_of(PINNED_REMOVAL_LAYOUTS);
    let manager = handed.derive("derive the manager over the linked store");
    let store = manager.common_git_dir().join("worktrees");
    let target = pinned_target(&pinned_removal_target(&handed.root, repository));
    let gate = handed.snapshot(SnapshotName::gates(0, 1, 1), tag);
    assert_eq!(
        gate.path(),
        manager.slot_path(gate.slot()).as_path(),
        "{tag}: this manager places the snapshot's slot at the snapshot's checkout"
    );
    let alpha = Slot::Task {
        key: "alpha".to_owned(),
        generation: 1,
    };
    let beta = Slot::Task {
        key: "beta".to_owned(),
        generation: 1,
    };
    let alpha_checkout = manager.slot_path(&alpha);
    let beta_checkout = manager.slot_path(&beta);
    let entry_of = |checkout: &Path| target.join(checkout.file_name().expect("a checkout name"));
    let alpha_entry = entry_of(alpha_checkout.as_path());
    let gate_entry = entry_of(gate.path());
    let beta_entry = entry_of(beta_checkout.as_path());
    for entry in [&alpha_entry, &gate_entry, &beta_entry] {
        assert!(
            entry.join("gitdir").is_file(),
            "{tag}: the registration moved with its store, below the target: {}",
            entry.display()
        );
    }
    let foreign = target.join("foreign");
    fs::create_dir_all(&foreign).expect("a registration no removal binds");
    let elsewhere = handed.root.join("elsewhere").join(".git");
    fs::write(foreign.join("gitdir"), format!("{}\n", elsewhere.display()))
        .expect("its gitdir, an absolute path on every platform");
    fs::write(foreign.join("locked"), b"another repository's\n").expect("its locked");
    let foreign_before = snapshot(&foreign);

    manager
        .remove_snapshot(&mut NoHooks, &gate)
        .unwrap_or_else(|error| panic!("{tag}: the snapshot's removal: {error}"));
    manager
        .remove_worktree(&mut NoHooks, &alpha)
        .unwrap_or_else(|error| panic!("{tag}: alpha's removal: {error}"));
    for (checkout, entry) in [
        (gate.path(), gate_entry.as_path()),
        (alpha_checkout.as_path(), alpha_entry.as_path()),
    ] {
        assert!(
            !checkout.exists() && !entry.exists(),
            "{tag}: {} and its registration are removed",
            checkout.display()
        );
    }
    assert_eq!(
        snapshot(&foreign),
        foreign_before,
        "{tag}: the registration no removal bound is untouched"
    );
    assert_pinned_link(&store, &target, tag);

    fs::remove_dir_all(&foreign).expect("the foreign registration goes by hand");
    manager
        .remove_worktree(&mut NoHooks, &beta)
        .unwrap_or_else(|error| panic!("{tag}: beta's removal: {error}"));
    assert!(!beta_checkout.exists(), "{tag}: beta is removed");
    assert!(
        fs::read_dir(&target)
            .unwrap_or_else(|error| panic!("{tag}: the emptied target is kept: {error}"))
            .next()
            .is_none(),
        "{tag}: the last removal emptied the target and left it"
    );
    assert_pinned_link(&store, &target, tag);
}

/// The child of
/// [`staging_and_scrub::a_pinned_store_lost_before_its_removal_refuses_before_the_checkout_is_touched`]:
/// the case its parent names, over the store its parent linked. It derives the
/// manager under the inherited value, then makes everything T-PIN-2 made after
/// its derivation, in the same order, the loss and the removal among them, and
/// every one of its assertions.
#[test]
#[ignore = "linked child of the pinned-store tests"]
fn pinned_store_lost_child() {
    let handed = PinChild::handed();
    let (case, (loss, at_hook, found)) = handed.case_of(PIN_LOSS_CASES);
    let manager = handed.derive("derive the manager over the linked store");
    let slot = Slot::Task {
        key: "alpha".to_owned(),
        generation: 1,
    };
    let checkout = manager.slot_path(&slot);
    let store = manager.common_git_dir().join("worktrees");
    let target = pinned_target(&handed.root.join("pinned"));
    write_file(&checkout.join("work.txt"), b"the attempt's work\n");
    let entry = target.join(checkout.file_name().expect("a checkout name"));
    fs::write(entry.join("locked"), b"held\n").expect("a locked marker");
    let entry_before = snapshot(&entry);
    let checkout_before = snapshot(&checkout);
    let substitute = handed.root.join("substitute");
    let result = if at_hook {
        let mut hooks = LoseStoreAtBefore {
            site: slot.remove_site(),
            store: store.clone(),
            entry: entry.clone(),
            loss,
            substitute: substitute.clone(),
        };
        manager.remove_worktree(&mut hooks, &slot)
    } else {
        lose_store(&store, &entry, loss, &substitute);
        manager.remove_worktree(&mut NoHooks, &slot)
    };
    let error = result.expect_err(&format!("{case}: the removal refuses"));
    let message = refusal_of(&error);
    assert!(
        message.contains("when this run's manager was derived") && message.contains(found),
        "{case}: the refusal names the pinned store's loss as `{found}`: {message}"
    );
    assert_eq!(
        snapshot(&checkout),
        checkout_before,
        "{case}: the checkout is untouched"
    );
    assert_eq!(
        snapshot(&entry),
        entry_before,
        "{case}: the pinned entry is untouched"
    );
    let name = entry.file_name().expect("an entry name");
    let copy = match loss {
        StoreLoss::Removed => None,
        StoreLoss::PlainDirectory => Some(store.join(name)),
        StoreLoss::Repointed => Some(substitute.join(name)),
    };
    if let Some(copy) = copy {
        assert_eq!(
            snapshot(&copy),
            entry_before,
            "{case}: the copy of the entry is untouched"
        );
    }
}

/// The child of
/// [`pinned_store_and_context::a_link_planted_below_a_pinned_target_at_the_before_hook_refuses_the_removal`]:
/// the case its parent names, over the store its parent linked. It derives the
/// manager under the inherited value, then makes everything T-PIN-3 made after
/// its derivation, in the same order, and every one of its assertions.
#[test]
#[ignore = "linked child of the pinned-store tests"]
fn link_below_pinned_target_child() {
    let handed = PinChild::handed();
    let (_, name) = handed.case_of(LINK_BELOW_TARGET_CASES);
    let file_link = !name.is_empty();
    let manager = handed.derive("derive the manager over the linked store");
    let slot = Slot::Task {
        key: "alpha".to_owned(),
        generation: 1,
    };
    let checkout = manager.slot_path(&slot);
    let target = pinned_target(&handed.root.join("pinned"));
    let entry = target.join(checkout.file_name().expect("a checkout name"));
    fs::write(entry.join("locked"), b"held\n").expect("a locked marker");
    let substituted = if file_link {
        entry.join(name)
    } else {
        entry.clone()
    };
    let victim = handed.root.join("victim");
    if file_link {
        fs::write(&victim, b"victim bytes\n").expect("the victim file");
    } else {
        copy_entry(&entry, &victim);
    }
    let victim_before = snapshot(&victim);
    let checkout_before = snapshot(&checkout);
    let mut hooks = SubstituteAtBefore {
        site: slot.remove_site(),
        target: substituted.clone(),
        moved: substituted.with_extension("moved-away"),
        victim: victim.clone(),
        file_link,
    };
    let error = manager
        .remove_worktree(&mut hooks, &slot)
        .expect_err("a link below the pinned target refuses");
    let message = refusal_of(&error);
    assert!(
        message.contains("symlink or reparse point")
            && message.contains(&substituted.display().to_string()),
        "{}: the refusal names the link: {message}",
        substituted.display()
    );
    assert_eq!(
        snapshot(&victim),
        victim_before,
        "{}: the victim is untouched",
        substituted.display()
    );
    assert_eq!(
        snapshot(&checkout),
        checkout_before,
        "{}: the checkout is untouched",
        substituted.display()
    );
}

/// The child of
/// [`staging_and_scrub::a_pinned_target_exchanged_for_a_link_at_the_before_hook_refuses_the_removal`],
/// over the store its parent linked. It derives the manager under the
/// inherited value, then makes everything T-PIN-4 made after its derivation, in
/// the same order, and every one of its assertions.
#[test]
#[ignore = "linked child of the pinned-store tests"]
fn pinned_target_exchanged_child() {
    let handed = PinChild::handed();
    handed.case_of([("pin-target-exchanged", ())]);
    pinned_store_and_context::assert_exchanged_target_refused(&handed);
}

/// T-PIN-5: a store that was not a link when the manager was derived is not
/// pinned. A link planted there afterwards, the real store moved aside and a
/// link to a victim holding a copy of the bound entry put in its place,
/// refuses the removal at the link, as any link on the registration's chain
/// does, before the checkout is touched. That holds both at the removal's
/// `Before` hook and before its scan, and the victim and the moved store are
/// untouched.
#[test]
fn a_store_linked_after_derive_refuses_the_removal_at_the_link() {
    for (index, at_hook) in [true, false].into_iter().enumerate() {
        let fixture = Fixture::created(&format!("store-linked-after-{index}"));
        let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
        let checkout = fixture.manager.slot_path(&slot);
        let store = fixture.manager.common_git_dir().join("worktrees");
        let name = checkout.file_name().expect("a checkout name").to_owned();
        let victim = fixture.root.join("victim");
        copy_entry(&store.join(&name), &victim.join(&name));
        let victim_before = snapshot(&victim.join(&name));
        let real_before = snapshot(&store.join(&name));
        let checkout_before = snapshot(&checkout);
        let moved = store.with_extension("moved-away");
        let result = if at_hook {
            let mut hooks = SubstituteAtBefore {
                site: slot.remove_site(),
                target: store.clone(),
                moved: moved.clone(),
                victim: victim.clone(),
                file_link: false,
            };
            fixture.manager.remove_worktree(&mut hooks, &slot)
        } else {
            fs::rename(&store, &moved).expect("move the real store aside");
            plant_directory_link(&victim, &store);
            fixture.manager.remove_worktree(&mut NoHooks, &slot)
        };
        let error = result.expect_err("a link made after derivation refuses");
        let message = refusal_of(&error);
        assert!(
            message.contains("symlink or reparse point")
                && message.contains(&store.display().to_string()),
            "at the hook {at_hook}: the refusal names the link: {message}"
        );
        assert_eq!(
            snapshot(&victim.join(&name)),
            victim_before,
            "at the hook {at_hook}: the victim is untouched"
        );
        assert_eq!(
            snapshot(&moved.join(&name)),
            real_before,
            "at the hook {at_hook}: the real store, moved aside, is untouched"
        );
        assert_eq!(
            snapshot(&checkout),
            checkout_before,
            "at the hook {at_hook}: the checkout is untouched"
        );
    }
}

/// The child of [`staging_and_scrub::a_registration_rebound_under_a_pinned_store_keeps_its_admin_state`],
/// over the store its parent linked. It derives the manager under the
/// inherited value, then makes everything T-PIN-6 made after its derivation, in
/// the same order, and every one of its assertions.
#[test]
#[ignore = "linked child of the pinned-store tests"]
fn registration_rebound_under_pin_child() {
    struct RewriteGitdirAtBefore {
        site: EffectSiteId,
        gitdir: PathBuf,
        replacement: PathBuf,
    }

    impl EffectHooks for RewriteGitdirAtBefore {
        fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
            if site == self.site && phase == HookPhase::Before {
                fs::write(&self.gitdir, format!("{}\n", self.replacement.display()))
                    .expect("rewrite the registration's identity");
            }
            Injection::Proceed
        }

        fn refusal_cause(&self) -> Option<String> {
            None
        }
    }

    let handed = PinChild::handed();
    handed.case_of([("pin-rebound", ())]);
    let manager = handed.derive("derive the manager over the linked store");
    let slot = Slot::Task {
        key: "alpha".to_owned(),
        generation: 1,
    };
    let checkout = manager.slot_path(&slot);
    let target = pinned_target(&handed.root.join("pinned"));
    let entry = target.join(checkout.file_name().expect("a checkout name"));
    let locked = entry.join("locked");
    fs::write(&locked, b"do not remove\n").expect("a locked marker");
    let mut hooks = RewriteGitdirAtBefore {
        site: slot.remove_site(),
        gitdir: entry.join("gitdir"),
        replacement: handed.root.join("other").join(".git"),
    };
    let error = manager
        .remove_worktree(&mut hooks, &slot)
        .expect_err("a changed identity refuses");
    let message = refusal_of(&error);
    assert!(
        message.contains("changed identity before removal"),
        "the identity re-read refuses: {message}"
    );
    assert!(
        !checkout.exists(),
        "the checkout went first, as the removal's order has it"
    );
    assert!(
        locked.is_file() && entry.is_dir(),
        "`locked` and the entry are kept"
    );
}

/// T-PIN-7: a store link whose target is absent when the manager is derived is
/// not pinned, even once its target appears. The store's registration, Git's
/// own, moved with it to the link's target, is refused at the link, before the
/// checkout is touched, as any link on the registration's chain is.
///
/// **Admission.** The registration is made, the store moved and linked, and the
/// link's target taken away in this process, which inherits nothing. The
/// manager is derived, the target put back and the removal run in a
/// [`store_link_target_appears_child`] that inherits the run's canonical common
/// directory as an absolute `GIT_COMMON_DIR`: with nothing inherited R5's start
/// check fails the derivation closed on a store link it cannot resolve, and
/// under the inherited value it admits it without resolving the link.
#[test]
fn a_store_link_whose_target_appears_after_derive_is_not_pinned() {
    let fixture = Fixture::created("store-link-unpinned");
    fixture.add_task(&mut NoHooks, "alpha", 1);
    let later = fixture.root.join("later");
    let away = fixture.root.join("later-away");
    let store = fixture.manager.common_git_dir().join("worktrees");
    fs::rename(&store, &later)
        .expect("the store moved, with its registration, to the link's target");
    plant_directory_link(&later, &store);
    fs::rename(&later, &away).expect("its target gone at derivation");
    let outcome = run_pin_child(
        "store_link_target_appears_child",
        &fixture,
        "store-link-unpinned",
        &[],
    );
    report_cases(&[("store-link-unpinned".to_owned(), outcome)]);
}

/// The child of [`a_store_link_whose_target_appears_after_derive_is_not_pinned`],
/// over the store link its parent planted and whose target it took away. It
/// derives the manager under the inherited value, then makes everything T-PIN-7
/// made after its derivation, in the same order, and every one of its
/// assertions.
#[test]
#[ignore = "linked child of the pinned-store tests"]
fn store_link_target_appears_child() {
    let handed = PinChild::handed();
    handed.case_of([("store-link-unpinned", ())]);
    let manager = handed.derive("derive over a store link whose target is gone");
    let slot = Slot::Task {
        key: "alpha".to_owned(),
        generation: 1,
    };
    let checkout = manager.slot_path(&slot);
    let store = manager.common_git_dir().join("worktrees");
    fs::rename(handed.root.join("later-away"), handed.root.join("later")).expect("the target back");
    let checkout_before = snapshot(&checkout);
    let error = manager
        .remove_worktree(&mut NoHooks, &slot)
        .expect_err("an unpinned link refuses");
    let message = refusal_of(&error);
    assert!(
        message.contains("symlink or reparse point")
            && message.contains(&store.display().to_string()),
        "the refusal names the link: {message}"
    );
    assert_eq!(
        snapshot(&checkout),
        checkout_before,
        "the checkout is untouched"
    );
}

/// A committed repository at `path` holding `files`, made in this process's
/// own environment, which sets none of the names under test. Automatic
/// maintenance is off, as it is for every Git child the engine runs: a commit
/// detaches it since Git 2.47, so it can still be running in the `.git` a test
/// copies next.
#[cfg(unix)]
fn context_repository(path: &Path, files: &[(&str, &str)]) {
    fs::create_dir_all(path).expect("a repository's directory");
    git(path, &["init", "-q", "-b", "main"]);
    git(path, &["config", "user.email", "tests@upstroke.local"]);
    git(path, &["config", "user.name", "upstroke tests"]);
    git(path, &["config", "maintenance.auto", "false"]);
    for (name, content) in files {
        write_file(&path.join(name), content.as_bytes());
    }
    git(path, &["add", "-A"]);
    git(path, &["commit", "-q", "-m", "initial"]);
}

/// `from` copied to `to`, file by file, links as links.
#[cfg(unix)]
fn context_copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("a copy's directory");
    for entry in fs::read_dir(from).expect("read a directory to copy") {
        let entry = entry.expect("a directory entry");
        let target = to.join(entry.file_name());
        let kind = entry.file_type().expect("an entry's type");
        if kind.is_dir() {
            context_copy_tree(&entry.path(), &target);
        } else if kind.is_symlink() {
            let link = fs::read_link(entry.path()).expect("a link's target");
            std::os::unix::fs::symlink(link, &target).expect("copy a link");
        } else if let Err(error) = fs::copy(entry.path(), &target) {
            panic!(
                "copy a file: {} to {}, listed as {kind:?}, now {:?}: {error}",
                entry.path().display(),
                target.display(),
                fs::symlink_metadata(entry.path()).map(|metadata| metadata.file_type())
            );
        }
    }
}

/// The index of the linked work tree at `slot` that `git worktree add` gave
/// it, read through its own `.git` file and nothing inherited.
#[cfg(unix)]
fn context_own_index_lists(slot: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;

    let gitfile = fs::read(slot.join(".git")).expect("the slot's .git file");
    let admin = gitfile
        .strip_prefix(b"gitdir: ")
        .and_then(|rest| rest.strip_suffix(b"\n"))
        .expect("a gitfile");
    let admin = slot.join(std::ffi::OsStr::from_bytes(admin));
    let mut command = Command::new("git");
    for name in WORK_TREE_SELECTORS.iter().chain([&COMMON_DIR]) {
        command.env_remove(name);
    }
    let output = command
        .arg("--git-dir")
        .arg(&admin)
        .args(["ls-files", "--cached"])
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "the slot's own index: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// The seven sequences of
/// [`the_managers_slot_add_and_reads_shed_the_work_tree_context_and_its_base_keeps_it`],
/// each run in an isolated child whose environment alone carries the names
/// it inherits. The parent builds each layout in its own environment, keeps
/// the bytes the child must leave alone, and compares them afterwards.
///
/// FUB-D9-ENV's and CR-1's sequences inherit a `GIT_INDEX_FILE` naming the
/// user's index, which holds a change of the user's own: the slot add, and two
/// incarnations' slots, must leave it as it is. D1's layout inherits `GIT_DIR`
/// and `GIT_WORK_TREE` selecting `B.git` for `A/work` inside `A`: `derive`
/// and `object_exists` read `B.git` at the base, and the slot's work lands in
/// `B.git`. The quiescence read happens after the user stages a change in the
/// index an inherited `GIT_INDEX_FILE` names, and must read the slot's own.
/// The newline layout's worker add lands in the slot's own index. C4's layout
/// inherits an absolute `GIT_COMMON_DIR` naming a repository whose `worktrees`
/// directory is a link into another repository, and C5's the same link under
/// a relative `GIT_COMMON_DIR` that names the run's common directory from the
/// base and from the manager's slot, six levels below the scratch root as a
/// production gate snapshot is: in both, the verification finds no foreign
/// repository, the commit at the base succeeds, and the other repository's
/// objects and refs are not written.
#[cfg(unix)]
#[test]
fn the_managers_slot_add_and_reads_shed_the_work_tree_context_and_its_base_keeps_it() {
    let mut failures: Vec<String> = Vec::new();
    for sequence in [
        "FUB-D9-ENV",
        "CR-1",
        "D1",
        "quiescence",
        "newline",
        "C4",
        "C5",
    ] {
        let tree = scratch("work-tree-context");
        let root = tree.path();
        fs::create_dir(root.join("private")).expect("the private root");
        let mut names: Vec<(&str, OsString)> = Vec::new();
        let mut watched: Vec<PathBuf> = Vec::new();
        let mut common = None;
        match sequence {
            "FUB-D9-ENV" | "CR-1" | "quiescence" => {
                let managed = root.join("managed");
                context_repository(
                    &managed,
                    &[("README.md", "base\n"), ("tracked.txt", "base\n")],
                );
                if sequence == "CR-1" {
                    git(&managed, &["checkout", "-q", "-b", "side"]);
                    write_file(&managed.join("side.txt"), b"side\n");
                    git(&managed, &["add", "side.txt"]);
                    git(&managed, &["commit", "-q", "-m", "side"]);
                    git(&managed, &["checkout", "-q", "main"]);
                }
                if sequence == "FUB-D9-ENV" {
                    write_file(&managed.join("tracked.txt"), b"user staged\n");
                    git(&managed, &["add", "tracked.txt"]);
                }
                names.push((
                    "GIT_INDEX_FILE",
                    managed.join(".git/index").into_os_string(),
                ));
                if sequence != "quiescence" {
                    watched.push(managed.join(".git/index"));
                }
            }
            "D1" => {
                let enclosing = root.join("A");
                context_repository(
                    &enclosing,
                    &[("README.md", "A\n"), ("work/shared.txt", "base\n")],
                );
                let work = enclosing.join("work");
                write_file(&work.join("shared.txt"), b"user-staged\n");
                git(&enclosing, &["add", "work/shared.txt"]);
                write_file(&work.join("shared.txt"), b"base\n");
                let selected = root.join("B.git");
                let selection = [
                    ("GIT_DIR", selected.as_os_str()),
                    ("GIT_WORK_TREE", work.as_os_str()),
                ];
                for args in [
                    ["init", "-q", "-b", "main"].as_slice(),
                    ["add", "shared.txt"].as_slice(),
                    [
                        "-c",
                        "user.name=upstroke tests",
                        "-c",
                        "user.email=tests@upstroke.local",
                        "commit",
                        "-q",
                        "-m",
                        "B: initial",
                    ]
                    .as_slice(),
                ] {
                    let output = Command::new("git")
                        .current_dir(&work)
                        .envs(selection)
                        .args(args)
                        .output()
                        .expect("run git");
                    assert!(output.status.success(), "{args:?}: {output:?}");
                }
                names = selection
                    .iter()
                    .map(|(name, value)| (*name, value.to_os_string()))
                    .collect();
                watched.extend([enclosing.join(".git/index"), enclosing.join(".git/HEAD")]);
                common = Some(fs::canonicalize(&selected).expect("B.git"));
            }
            "newline" => {
                let repository = root.join("repo\nname");
                context_repository(&repository, &[("README.md", "readme\n")]);
                names.push(("GIT_DIR", repository.join(".git").into_os_string()));
            }
            _ => {
                let base = if sequence == "C4" {
                    root.join("base")
                } else {
                    root.join("checkouts/user/x/y/z/base")
                };
                context_repository(&base, &[("README.md", "base\n"), ("shared.txt", "seed\n")]);
                let other = root.join("other");
                context_copy_tree(&base, &other);
                fs::create_dir(other.join(".git/worktrees")).expect("the other registry");
                std::os::unix::fs::symlink(
                    other.join(".git/worktrees"),
                    base.join(".git/worktrees"),
                )
                .expect("the run's registry, a link into the other repository");
                let value = if sequence == "C4" {
                    base.join(".git").into_os_string()
                } else {
                    OsString::from("../../../../../../checkouts/user/x/y/z/base/.git")
                };
                names.push((COMMON_DIR, value));
                watched.extend([other.join(".git/objects"), other.join(".git/refs")]);
                common =
                    Some(fs::canonicalize(base.join(".git")).expect("the run's common directory"));
            }
        }
        let before: Vec<_> = watched
            .iter()
            .map(|path| context_tree_bytes(path))
            .collect();
        let common = common.unwrap_or_default();
        let mut vars: Vec<(&str, &std::ffi::OsStr)> = names
            .iter()
            .map(|(name, value)| (*name, value.as_os_str()))
            .collect();
        vars.push((CONTEXT_SEQUENCE, std::ffi::OsStr::new(sequence)));
        vars.push((CONTEXT_ROOT, root.as_os_str()));
        vars.push((CONTEXT_COMMON, common.as_os_str()));
        let ended = crate::agent::proc::test_support::run_test_isolated(
            "workspace_manager::tests::work_tree_context_sequence_helper",
            &vars,
            std::time::Duration::from_secs(180),
        );
        if !(ended.status.is_some_and(|status| status.success())
            && ended.stdout.contains("1 passed"))
        {
            failures.push(format!("{sequence}: {ended}"));
            continue;
        }
        for (path, earlier) in watched.iter().zip(&before) {
            if context_tree_bytes(path) != *earlier {
                failures.push(format!("{sequence}: {} was written", path.display()));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} of the seven sequences failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// The child of
/// [`the_managers_slot_add_and_reads_shed_the_work_tree_context_and_its_base_keeps_it`]:
/// one sequence, under the names its environment inherited, through the
/// manager's own API and, for the worker, the host runner.
#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn work_tree_context_sequence_helper() {
    let Some(sequence) = std::env::var_os(CONTEXT_SEQUENCE) else {
        return;
    };
    pinned_store_and_context::run_work_tree_context_sequence(&sequence);
}

/// A relative `GIT_COMMON_DIR` inherited right at the base, `../common`, with
/// a copy of the run's common directory beside the manager's slot, the draft's
/// design lens's construction. The slot add, a file staged in the slot, the
/// manager's capture and the commit at the base all address the run's common
/// directory: the verification in the slot finds the base's, the commit holds
/// the captured tree, and the copy beside the slot is not written. The copy is
/// made before the add, because Git's own checkout child of `git worktree add`
/// reads objects through the relative value from the new work tree on Git 2.43
/// and 2.50.
#[cfg(unix)]
#[test]
fn a_relative_common_dir_resolves_to_the_runs_common_dir_in_a_slot() {
    let tree = scratch("relative-common-dir");
    let root = tree.path();
    let managed = root.join("managed");
    context_repository(
        &managed,
        &[("README.md", "readme\n"), ("shared.txt", "base\n")],
    );
    context_copy_tree(&managed.join(".git"), &root.join("common"));
    fs::create_dir(root.join("private")).expect("the private root");
    let common = fs::canonicalize(root.join("common")).expect("the run's common directory");
    let ended = crate::agent::proc::test_support::run_test_isolated(
        "workspace_manager::tests::relative_common_dir_slot_helper",
        &[
            (COMMON_DIR, std::ffi::OsStr::new("../common")),
            (CONTEXT_ROOT, root.as_os_str()),
            (CONTEXT_COMMON, common.as_os_str()),
        ],
        std::time::Duration::from_secs(180),
    );
    assert!(
        ended.status.is_some_and(|status| status.success()) && ended.stdout.contains("1 passed"),
        "{ended}"
    );
}

/// The child of [`a_relative_common_dir_resolves_to_the_runs_common_dir_in_a_slot`].
#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn relative_common_dir_slot_helper() {
    let Some(root) = std::env::var_os(CONTEXT_ROOT).map(PathBuf::from) else {
        return;
    };
    pinned_store_and_context::assert_relative_common_dir_in_slot(&root);
}

// -----------------------------------------------------------------------
// R5: the two schema-4 start refusals (R-C-RELSTORE; R-C-REGISTRY part 1)
// -----------------------------------------------------------------------

/// R-C-REGISTRY part 1's rule at the check itself (this head's function; the
/// red/green rows are the `derive` witnesses in `tests.rs` and `staging_and_scrub`), over real directories,
/// each layout under a common directory of its own. A link is a symbolic link
/// on Unix and a junction on Windows ([`plant_directory_link`]), so the
/// Windows legs execute the junction rows.
#[test]
fn a_worktrees_registry_refuses_exactly_when_its_canonical_parent_is_not_the_common_directory() {
    let tree = scratch("linked-registry-check");
    let root = strip_verbatim(fs::canonicalize(tree.path()).expect("the canonical scratch root"));
    let other = root.join("other").join("worktrees");
    create_dir(&other);
    let layout = |name: &str| {
        let common = root.join(name);
        create_dir(&common);
        let entry = common.join("worktrees");
        (common, entry)
    };

    let (common, _) = layout("absent");
    assert!(
        refuse_linked_registry(&common, false).is_ok(),
        "an absent registry, which Git makes a directory"
    );

    let (common, entry) = layout("plain");
    create_dir(&entry);
    assert!(
        refuse_linked_registry(&common, false).is_ok(),
        "a plain directory"
    );

    let (common, entry) = layout("beside");
    create_dir(&common.join("registry"));
    plant_directory_link(&common.join("registry"), &entry);
    assert!(
        refuse_linked_registry(&common, false).is_ok(),
        "a link to a direct child of the common directory, whose record still names it"
    );

    let (common, entry) = layout("linked");
    plant_directory_link(&other, &entry);
    let refused =
        refuse_linked_registry(&common, false).expect_err("a link into another directory refuses");
    assert_names_entry_and_target(&refused, &entry, &other);
    assert!(
        refuse_linked_registry(&common, true).is_ok(),
        "with a `GIT_COMMON_DIR` inherited it is part 2's layout, accepted and not refused"
    );

    let (common, entry) = layout("chained");
    let hop = root.join("hop");
    plant_directory_link(&other, &hop);
    plant_directory_link(&hop, &entry);
    let refused = refuse_linked_registry(&common, false).expect_err("a chain of links refuses");
    assert_names_entry_and_target(&refused, &entry, &other);

    let (common, entry) = layout("nested");
    let nested = common.join("nested").join("worktrees");
    create_dir(&nested);
    plant_directory_link(&nested, &entry);
    let refused = refuse_linked_registry(&common, false)
        .expect_err("a link inside the common directory whose parent is elsewhere refuses");
    assert_names_entry_and_target(&refused, &entry, &nested);

    let (common, entry) = layout("dangling");
    let gone = root.join("gone");
    create_dir(&gone);
    plant_directory_link(&gone, &entry);
    fs::remove_dir(&gone).expect("remove the link's target");
    let error = refuse_linked_registry(&common, false)
        .expect_err("a link whose target is gone is not passed as unlinked");
    assert!(matches!(error, UpstrokeError::Io { .. }), "{error}");
}

/// RG-1 and RG-4, the "symlinked registry, nothing inherited" slot run: green
/// here, where `derive` refuses before any slot and the linked repository's
/// registry, objects and refs stay as they were. Without the check -- at a
/// master that lacks it, or with it dropped from `derive`, the mutation -- the
/// slot add registers the run's work tree in the linked repository's
/// `worktrees`, and the test is red there, at the registry. The capture after
/// it is refused by the manager's guarded read, by the original registration
/// rule, before anything is staged, so the objects and refs watched beside the
/// registry are not where it turns red.
#[cfg(unix)]
#[test]
fn a_registry_linked_into_another_repository_is_refused_before_a_slot_run_writes_there() {
    assert!(
        std::env::var_os(COMMON_DIR).is_none(),
        "the condition under test is that no `GIT_COMMON_DIR` is inherited, and this process \
         inherits one"
    );
    let tree = scratch("linked-registry-slot");
    let root = tree.path();
    let base = root.join("base");
    context_repository(&base, &[("README.md", "base\n"), ("shared.txt", "seed\n")]);
    let other = root.join("other");
    context_copy_tree(&base, &other);
    fs::create_dir(other.join(".git/worktrees")).expect("the other repository's registry");
    std::os::unix::fs::symlink(other.join(".git/worktrees"), base.join(".git/worktrees"))
        .expect("the run's registry, a link into the other repository");
    fs::create_dir(root.join("private")).expect("the private root");
    let watched = [
        other.join(".git/worktrees"),
        other.join(".git/objects"),
        other.join(".git/refs"),
    ];
    let before: Vec<_> = watched
        .iter()
        .map(|path| context_tree_bytes(path))
        .collect();
    let derived = WorkspaceManager::derive(
        &base,
        &root.join("private"),
        super::fixture::RUN_ID,
        "inc-linked",
    );
    if let Ok(manager) = &derived {
        let _ = slot_run_writing_a_file(manager, &base, "linked");
    }
    for (path, earlier) in watched.iter().zip(&before) {
        assert!(
            context_tree_bytes(path) == *earlier,
            "{} was written: the slot run reached the linked repository",
            path.display()
        );
    }
    let error = derived.expect_err("the linked registry refuses before any slot");
    let common = fs::canonicalize(base.join(".git")).expect("the run's common directory");
    let target = fs::canonicalize(other.join(".git/worktrees")).expect("the link's target");
    assert_names_entry_and_target(&error, &common.join("worktrees"), &target);
}

/// [`RelativeNameLayout`] under a scratch tree tagged `tag`.
#[cfg(unix)]
fn relative_name_layout(tag: &str) -> RelativeNameLayout {
    let tree = scratch(tag);
    let root = tree.path();
    let managed = root.join("managed");
    context_repository(&managed, &[("README.md", "readme\n")]);
    fs::create_dir(root.join("private")).expect("the private root");
    let manager = WorkspaceManager::derive(
        &managed,
        &root.join("private"),
        super::fixture::RUN_ID,
        "inc-clean",
    )
    .expect("derive in this process's environment, which sets none of the names");
    manager
        .create_execution_root(&mut NoHooks)
        .expect("the execution root");
    let store = fs::canonicalize(managed.join(".git/objects")).expect("the run's store");
    RelativeNameLayout {
        tree,
        manager,
        store,
    }
}

/// RS-6 and RS-7, the "REL objects, sibling" slot run: the coordinator inherits
/// `GIT_OBJECT_DIRECTORY=../objects`, which at the base names the run's store,
/// and a store copied beside the slot is where the same value lands from the
/// slot. Red at the bound master, where the slot run's capture writes its
/// objects into the store beside the slot; green here, where `derive`
/// refuses, naming the variable and saying to export it as an
/// absolute path, and no slot or intent is made and the store beside the slot
/// stays as it was. Removing the check from `derive`, the mutation, makes it
/// red again.
#[cfg(unix)]
#[test]
fn a_relative_object_directory_is_refused_before_the_store_beside_the_slot_is_written() {
    let tree = scratch("relative-object-directory");
    let root = tree.path();
    let managed = root.join("managed");
    context_repository(
        &managed,
        &[("README.md", "readme\n"), ("shared.txt", "base\n")],
    );
    context_copy_tree(&managed.join(".git/objects"), &root.join("objects"));
    fs::create_dir(root.join("private")).expect("the private root");
    let manager = WorkspaceManager::derive(
        &managed,
        &root.join("private"),
        super::fixture::RUN_ID,
        "inc-clean",
    )
    .expect("derive in this process's environment, which sets none of the names");
    manager
        .create_execution_root(&mut NoHooks)
        .expect("the execution root");
    let tasks = manager.execution_root().join("tasks");
    let beside = tasks.join("objects");
    context_copy_tree(&root.join("objects"), &beside);
    let before = context_tree_bytes(&beside);
    let ended = crate::agent::proc::test_support::run_test_isolated(
        "workspace_manager::tests::relative_name_derive_helper",
        &[
            ("GIT_OBJECT_DIRECTORY", OsStr::new("../objects")),
            (CONTEXT_ROOT, root.as_os_str()),
            (CONTEXT_SEQUENCE, OsStr::new("slot")),
        ],
        std::time::Duration::from_secs(180),
    );
    assert!(
        ended.status.is_some_and(|status| status.success()) && ended.stdout.contains("1 passed"),
        "{ended}"
    );
    assert!(
        context_tree_bytes(&beside) == before,
        "the store beside the slot was written: under the inherited relative object directory \
         the slot run's objects landed there\n{ended}"
    );
    assert!(
        ended.stdout.contains(DERIVE_ERROR)
            && ended
                .stdout
                .contains("the inherited `GIT_OBJECT_DIRECTORY` is `../objects`")
            && ended
                .stdout
                .contains("export `GIT_OBJECT_DIRECTORY` as an absolute path"),
        "`derive` refuses, naming the variable: {ended}"
    );
    assert_eq!(
        entry_names(&tasks),
        ["objects"],
        "no slot was made beside the store"
    );
    assert!(
        entry_names(&manager.execution_root().join("intents")).is_empty(),
        "no intent was written"
    );
}

/// The child of `a_relative_object_directory_is_refused_before_the_store_beside_the_slot_is_written`
/// above and `staging_and_scrub::{derive_refuses_each_relative_repository_wide_name_before_any_slot,
/// derive_accepts_each_absolute_repository_wide_name}`: `derive` over the
/// managed checkout the parent made, under the names its environment
/// inherited, and, when the parent asked for it and nothing refused, the slot
/// run.
#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn relative_name_derive_helper() {
    let Some(root) = std::env::var_os(CONTEXT_ROOT).map(PathBuf::from) else {
        return;
    };
    let base = root.join("managed");
    match WorkspaceManager::derive(
        &base,
        &root.join("private"),
        super::fixture::RUN_ID,
        "inc-relative",
    ) {
        Err(error) => println!("{DERIVE_ERROR}{error}"),
        Ok(manager) => {
            println!("{DERIVE_DERIVED}");
            if std::env::var_os(CONTEXT_SEQUENCE).is_some() {
                let _ = slot_run_writing_a_file(&manager, &base, "relative");
            }
        }
    }
}

#[test]
#[ignore = "subprocess helper"]
fn core_ignorecase_helper() {
    if std::env::var_os(REPLACEMENT_WITNESS).is_none() {
        return;
    }
    let scope = std::env::var(IGNORECASE_SCOPE).expect("the scope this child measures");
    let marker = PathBuf::from(std::env::var_os(IGNORECASE_MARKER).expect("the marker"));
    write_file(&marker, b"ran\n");
    pinned_store_and_context::assert_core_ignorecase(&scope);
}

use discovery_and_substitution::{
    HOSTILE_SLOT_NAMES, NOT_A_REPOSITORY, SCAFFOLDING, SubstitutionCase, all_objects,
    assert_the_refusal_names_the_held_base, every_primitive,
    exchange_the_base_at_a_commit_tree_funnel, has_sampling_command, panic_message, root_state,
    slot_taking_fallible_primitives, slot_taking_fallible_primitives_in, snapshot, victim_clone,
};
#[cfg(unix)]
use hooks_and_worktree_helpers::a_sibling_snapshot;
use hooks_and_worktree_helpers::{
    ABSENT_COMMIT, Planted, TEMP_FOLDS_CASE, an_integration_ref_beside_a_torn_registration,
    assert_enumeration_dies_on, child_module_path, hooks_routing_census, loose_objects,
    null_new_value_refuses_and_raw_git_would_not, prune_names, relative_from, status_record,
    this_modules_sources, tree_bytes, unused_alphabetic_fan_out_pair, worktree_index,
};
use incarnations_and_scrub_helpers::{
    AtPhase, CrossKindInstances, INSTANCE_KILL_INCARNATION, INSTANCE_KILL_PHASE,
    INSTANCE_KILL_ROOT, INSTANCE_KILL_SLOT, a_conflicted_repair_slot, add_tracked,
    assert_only_own_instances, assert_root_stands, git_version, healthy_instance, instance_census,
    instance_directories_of, intent_names, is_instance_of, late_add, of_incarnation,
    plant_an_unreadable_registration, reclaim_slot, record_a_resolution, refused_naming,
    registered_instances_of, remove_root_as_finalization_does, report_cases, scrub_kind,
    slot_git_dir, snapshots_only, stop_a_cross_kind_scrub_at_every_phase, synced_directories,
    task_slot_at, tasks_only,
};
#[cfg(unix)]
use incarnations_and_scrub_helpers::{
    F_LINKED_BASE, F_LINKED_ROOT, F_LINKED_SEQUENCE, LATE_ADD_HOLD, LATE_ADD_REAL_GIT,
    LATE_ADD_ROOT, WITNESS_BOUND, assert_successor_intact, await_marker, real_git,
    successor_takes_the_slot,
};
#[cfg(unix)]
use pinned_store_and_context::{
    CONTEXT_COMMON, CONTEXT_ROOT, CONTEXT_SEQUENCE, DERIVE_DERIVED, DERIVE_ERROR,
    RelativeNameLayout, context_tree_bytes, derive_in_a_child, entry_names,
    slot_run_writing_a_file,
};
use pinned_store_and_context::{
    Classified, IGNORECASE_MARKER, IGNORECASE_SCOPE, LINK_BELOW_TARGET_CASES, LoseStoreAtBefore,
    PIN_LOSS_CASES, PINNED_REMOVAL_LAYOUTS, PinChild, StoreLoss, assert_names_entry_and_target,
    assert_pinned_link, lose_store, only, pinned_removal_target, pinned_target, rooted,
    run_pin_child,
};
use registry_access_and_deadlines::{
    AtBefore, PRODUCTION_REGISTRY_DEADLINE, attempt_failed, await_contended, clock_entry_stands,
    clock_pause, contained, contract_key, line_from, registry_cycles_across, registry_refusal,
    result_through_cycles, store_listing, torn_by_another_process,
};
#[cfg(unix)]
use registry_access_and_deadlines::{commit_of, tree_with_a_git_path};
use replacement_and_probes::{
    ABORT_PROBE, EXIT_134_PROBE, EXIT_ONE_PROBE, HostileEnvironment, ID_UNREAD_RECORD, Leg,
    REPLACEMENT_CONTROL_PROBE, assert_a_role_process_sees_replacements, same_end,
};
use sampling_commands_and_budgets::{
    BudgetSpecError, LaunchEnd, MAX_REPLAY_BUDGET_US, SAMPLED_LAUNCHES, SAMPLED_SITES,
    SampledArgvCounts, SampledLaunch, SamplingRun, budget_from_var, classify, is_mingw_real_git,
    launch_end, may_sample_as_git, measure_budget, parse_budget_spec, replayed_budget, sample_slot,
    sampled_argv_counts, sampled_command, tally,
};
#[cfg(unix)]
use sampling_rungs_and_reports::head_reflog;
use sampling_rungs_and_reports::{
    RUNG_SPIN_WITHIN, RUNG_TEST_OVERSHOOT, RUNG_TEST_TICK, RecoveryRefused, kill_git_child,
    recover_sample, report_sample, wait_out_rung_on_a_fake_clock,
};

#[cfg(test)]
mod containment_and_replay;
#[cfg(test)]
mod discovery_and_substitution;
#[cfg(test)]
mod hooks_and_worktree_helpers;
#[cfg(test)]
mod incarnations_and_scrub_helpers;
#[cfg(test)]
mod pinned_store_and_context;
#[cfg(test)]
mod refs_and_intents;
#[cfg(test)]
mod registry_access_and_deadlines;
#[cfg(test)]
mod registry_cycles;
#[cfg(test)]
mod replacement_and_probes;
#[cfg(test)]
mod residue_and_locks;
#[cfg(test)]
mod sampling_commands_and_budgets;
#[cfg(test)]
mod sampling_rungs_and_reports;
#[cfg(test)]
mod snapshots_and_diffs;
#[cfg(test)]
mod staging_and_scrub;
