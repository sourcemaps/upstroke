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

#[cfg(test)]
mod containment_and_replay;
#[cfg(test)]
mod refs_and_intents;
#[cfg(test)]
mod registry_cycles;
#[cfg(test)]
mod residue_and_locks;
#[cfg(test)]
mod snapshots_and_diffs;
#[cfg(test)]
mod staging_and_scrub;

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

/// Every entry under `top`, by path relative to it: its kind, its permission
/// bits, and a file's bytes or a link's target. What "untouched" is measured by.
fn root_state(top: &Path) -> Vec<(PathBuf, String)> {
    fn mode(metadata: &fs::Metadata) -> u32 {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            metadata.permissions().mode()
        }
        #[cfg(not(unix))]
        {
            u32::from(metadata.permissions().readonly())
        }
    }
    let mut state = Vec::new();
    let mut pending = vec![top.to_path_buf()];
    while let Some(path) = pending.pop() {
        let metadata = fs::symlink_metadata(&path)
            .unwrap_or_else(|error| panic!("the state of {}: {error}", path.display()));
        let relative = path.strip_prefix(top).expect("under the top").to_path_buf();
        let kind = if metadata.file_type().is_symlink() {
            format!(
                "link to {}",
                fs::read_link(&path).expect("the link").display()
            )
        } else if metadata.is_dir() {
            for entry in fs::read_dir(&path).expect("list the directory") {
                pending.push(entry.expect("an entry").path());
            }
            format!("directory {:o}", mode(&metadata))
        } else {
            format!(
                "file {:o} {:?}",
                mode(&metadata),
                fs::read(&path).expect("the file's bytes")
            )
        };
        state.push((relative, kind));
    }
    state.sort();
    state
}

const SCAFFOLDING: [&str; 5] = ["intents", "tasks", "merge", "snapshots", "hooks-none"];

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

/// Run `body`, returning its panic message if it panicked.
///
/// **The panic hook is deliberately left alone.** An earlier version took it,
/// installed a no-op and restored it afterwards, to keep intentional panics
/// out of the test output. The hook is process-global and these tests run in
/// parallel, so two of them interleaving —
/// `A` takes `H` installs `a`; `B` takes `a` installs `b`; `A` restores `H`;
/// `B` restores `a` — leaves the process running with a no-op hook for good,
/// and every later panic anywhere in the suite loses its message and
/// backtrace. Tidy output is not worth that: the noise below is a few lines,
/// and the alternative silently disarms the diagnostics of every other test.
fn panic_message(body: impl FnOnce()) -> Option<String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(body))
        .err()
        .map(|payload| {
            payload
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                .unwrap_or_else(|| "<non-string panic payload>".to_owned())
        })
}

/// The refusal `sampled_command` gives for a site it does not handle. Matched
/// rather than assumed, so a panic for any *other* reason is not silently read
/// as absence — see [`has_sampling_command`].
const NO_SAMPLING_COMMAND: &str = "is not one of the four commands the contract samples";

/// Whether `sampled_command` handles `site`, distinguishing "does not handle
/// it" from "blew up for some other reason".
///
/// Treating *every* panic as absence was a real hole: an arm added to
/// `sampled_command` but omitted from `SAMPLED_SITES` — validating its slot
/// and panicking because the test supplies a task slot — read as absent, which
/// matched its absence from the list, and the drift went undetected. Measured.
fn has_sampling_command(site: EffectSiteId, fixture: &Fixture, slot: &Slot) -> bool {
    match panic_message(|| {
        let _unused = sampled_command(site, fixture, slot);
    }) {
        None => true,
        Some(message) if message.contains(NO_SAMPLING_COMMAND) => false,
        Some(message) => panic!(
            "`{}` panicked for a reason other than being unsampled, so this test cannot \
                 tell whether it has a command: {message}",
            site.name()
        ),
    }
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
        .remove_execution_root(&mut NoHooks)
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

/// Every funnel primitive, listed here rather than in production (§12: a
/// test-only item mid-file cuts the effects census's production region) and
/// pinned complete by the exhaustive match below, which stops compiling when
/// a variant is added without a place in the list.
fn every_primitive() -> Vec<Primitive> {
    use Primitive as P;
    let all = vec![
        P::CreateExecutionRoot,
        P::RemoveExecutionRoot,
        P::WriteIntent,
        P::RemoveIntent,
        P::AddWorktree,
        P::VerifyWorktree,
        P::RemoveWorktree,
        P::CandidateStage,
        P::CandidateWriteTree,
        P::ProposalCherryPick,
        P::RepairMaterialize,
        P::SnapshotCommitTree,
        P::CandidateCommitTree,
        P::CreateRef,
        P::CompareAndSwapRef,
        P::DeleteRef,
    ];
    for primitive in &all {
        match primitive {
            P::CreateExecutionRoot
            | P::RemoveExecutionRoot
            | P::WriteIntent
            | P::RemoveIntent
            | P::AddWorktree
            | P::VerifyWorktree
            | P::RemoveWorktree
            | P::CandidateStage
            | P::CandidateWriteTree
            | P::ProposalCherryPick
            | P::RepairMaterialize
            | P::SnapshotCommitTree
            | P::CandidateCommitTree
            | P::CreateRef
            | P::CompareAndSwapRef
            | P::DeleteRef => {}
        }
    }
    assert_eq!(all.len(), 16, "one entry per variant");
    all
}

/// One generated case's fixture, in the state its primitive needs.
struct SubstitutionCase {
    fixture: Fixture,
    primitive: Primitive,
    slot: Option<Slot>,
    registration: Option<PathBuf>,
    site: EffectSiteId,
    refname: String,
    /// The tree of `head`, for the two commit-tree primitives: read here so
    /// that `run` spawns nothing of its own between the plant and the call.
    tree: String,
}

impl SubstitutionCase {
    fn new(primitive: Primitive) -> Self {
        use Primitive as P;
        let created = !matches!(primitive, P::CreateExecutionRoot);
        let fixture = if created {
            Fixture::created("acted-through")
        } else {
            Fixture::new("acted-through")
        };
        let slot = fixture.task("table", 1);
        let refname = "refs/upstroke/test/table".to_owned();
        let mut registration = None;
        match primitive {
            P::RemoveIntent | P::AddWorktree => {
                fixture
                    .manager
                    .write_intent(&mut NoHooks, &slot)
                    .expect("write the intent");
            }
            P::VerifyWorktree
            | P::RemoveWorktree
            | P::CandidateStage
            | P::CandidateWriteTree
            | P::ProposalCherryPick
            | P::RepairMaterialize => {
                fixture.add_task(&mut NoHooks, "table", 1);
                if primitive == P::RemoveWorktree {
                    let path = fixture.manager.slot_path(&slot);
                    registration = fixture
                        .manager
                        .revalidate_removal(&path)
                        .expect("the registration");
                    assert!(registration.is_some(), "the added worktree is registered");
                }
            }
            P::CompareAndSwapRef | P::DeleteRef => {
                fixture
                    .manager
                    .create_ref_zero_old(
                        &mut NoHooks,
                        RefSite::CreateCandidates,
                        &refname,
                        &fixture.head,
                    )
                    .expect("the ref to move or delete");
            }
            P::CreateExecutionRoot
            | P::RemoveExecutionRoot
            | P::WriteIntent
            | P::SnapshotCommitTree
            | P::CandidateCommitTree
            | P::CreateRef => {}
        }
        let site = match primitive {
            P::CreateExecutionRoot => EffectSiteId::Worktree(WorktreeSite::CreateExecutionRoot),
            P::RemoveExecutionRoot => EffectSiteId::Worktree(WorktreeSite::RemoveExecutionRoot),
            P::WriteIntent => slot.write_intent_site(),
            P::RemoveIntent => slot.remove_intent_site(),
            P::AddWorktree => slot.add_site(),
            P::VerifyWorktree => EffectSiteId::Worktree(WorktreeSite::Verify),
            P::RemoveWorktree => slot.remove_site(),
            P::CandidateStage => EffectSiteId::Object(ObjectSite::CandidateStage),
            P::CandidateWriteTree => EffectSiteId::Object(ObjectSite::CandidateWriteTree),
            P::ProposalCherryPick => EffectSiteId::Object(ObjectSite::ProposalCherryPick),
            P::RepairMaterialize => EffectSiteId::Object(ObjectSite::RepairMaterialize),
            P::SnapshotCommitTree => EffectSiteId::Object(ObjectSite::SnapshotCommitTree),
            P::CandidateCommitTree => EffectSiteId::Object(ObjectSite::CandidateCommitTree),
            P::CreateRef => EffectSiteId::Ref(RefSite::CreateCandidates),
            P::CompareAndSwapRef => EffectSiteId::Ref(RefSite::CompareAndSwapIntegration),
            P::DeleteRef => EffectSiteId::Ref(RefSite::DeleteCandidatePin),
        };
        let slot = if matches!(
            primitive,
            P::CreateExecutionRoot
                | P::RemoveExecutionRoot
                | P::SnapshotCommitTree
                | P::CandidateCommitTree
                | P::CreateRef
                | P::CompareAndSwapRef
                | P::DeleteRef
        ) {
            None
        } else {
            Some(slot)
        };
        let tree = git(&fixture.base, &["rev-parse", "HEAD^{tree}"]);
        Self {
            fixture,
            primitive,
            slot,
            registration,
            site,
            refname,
            tree,
        }
    }

    fn paths(&self) -> Vec<(PathBuf, PathBuf, Leaf)> {
        self.fixture
            .manager
            .acted_through_paths(
                self.primitive,
                self.slot.as_ref(),
                self.registration.as_deref(),
            )
            .expect("the table resolves for a case built for it")
    }

    /// The other half of the table for this case.
    fn discovery_paths(&self) -> Vec<(PathBuf, Leaf)> {
        self.fixture
            .manager
            .git_discovery_paths(self.primitive, self.slot.as_ref())
            .expect("the table resolves for a case built for it")
    }

    /// A second slot's checkout, added beside the case's own: the working
    /// directory no primitive's table names. `None` before the execution
    /// root exists, which is the one case that cannot have one.
    fn sibling_checkout(&self) -> Option<PathBuf> {
        if self.primitive == Primitive::CreateExecutionRoot {
            return None;
        }
        let sibling = self.fixture.add_task(&mut NoHooks, "sibling", 1);
        Some(self.fixture.manager.slot_path(&sibling))
    }

    /// Where `candidate` is for this case, or `None` when this case has no
    /// such directory to poison — an unbuilt execution root, or a slot whose
    /// checkout the primitive has not created yet.
    fn candidate_path(&self, candidate: Candidate, sibling: Option<&Path>) -> Option<PathBuf> {
        let manager = &self.fixture.manager;
        let present = |path: PathBuf| path.is_dir().then_some(path);
        match candidate {
            Candidate::ManagedBase => present(self.fixture.base.clone()),
            Candidate::SlotCheckout => present(manager.slot_path(self.slot.as_ref()?)),
            Candidate::SiblingCheckout => present(sibling?.to_path_buf()),
            Candidate::SlotParent => present(manager.execution_root().join("tasks")),
            Candidate::ExecutionRoot => present(manager.execution_root().to_path_buf()),
            Candidate::PrivateRoot => present(self.fixture.private.clone()),
        }
    }

    fn run(&self, hooks: &mut dyn EffectHooks) -> Result<(), UpstrokeError> {
        use Primitive as P;
        let manager = &self.fixture.manager;
        let slot = self.slot.as_ref();
        let head = &self.fixture.head;
        let side = &self.fixture.side;
        let slot_of = || slot.expect("a slot primitive has a slot");
        match self.primitive {
            P::CreateExecutionRoot => manager.create_execution_root(hooks),
            P::RemoveExecutionRoot => manager.remove_execution_root(hooks).map(drop),
            P::WriteIntent => manager.write_intent(hooks, slot_of()),
            P::RemoveIntent => manager.remove_intent(hooks, slot_of()),
            P::AddWorktree => manager.add_worktree(hooks, slot_of(), head).map(drop),
            // The verdict is folded in: a case asks whether the primitive
            // did its work, and a `VerifyFailure` is a report that it could
            // not. The walked cases are unaffected — their refusal is the
            // outer `Err` and arrives before any verdict.
            P::VerifyWorktree => manager
                .verify_worktree(hooks, slot_of(), &Quiescence::AtBase(head.clone()))
                .and_then(|verdict| {
                    verdict.map_err(|failure| UpstrokeError::Git {
                        message: format!("the worktree is not quiescent: {failure:?}"),
                    })
                }),
            P::RemoveWorktree => manager.remove_worktree(hooks, slot_of()),
            P::CandidateStage => manager.candidate_stage(hooks, slot_of(), &[]),
            P::CandidateWriteTree => manager.candidate_write_tree(hooks, slot_of()).map(drop),
            P::ProposalCherryPick => manager
                .proposal_cherry_pick(hooks, slot_of(), side)
                .map(drop),
            P::RepairMaterialize => manager.repair_materialize(hooks, slot_of(), side).map(drop),
            P::SnapshotCommitTree => manager
                .snapshot_commit_tree(hooks, &self.tree, head)
                .map(drop),
            P::CandidateCommitTree => manager
                .candidate_commit_tree(hooks, &self.tree, head, "candidate")
                .map(drop),
            P::CreateRef => {
                manager.create_ref_zero_old(hooks, RefSite::CreateCandidates, &self.refname, head)
            }
            P::CompareAndSwapRef => manager.compare_and_swap_ref(
                hooks,
                RefSite::CompareAndSwapIntegration,
                &self.refname,
                head,
                side,
            ),
            P::DeleteRef => manager.delete_ref_expected_old(
                hooks,
                RefSite::DeleteCandidatePin,
                &self.refname,
                head,
            ),
        }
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

/// A victim's state: its bytes if a file, otherwise every entry's name and
/// kind one level down and every file's bytes.
fn snapshot(victim: &Path) -> Vec<(String, Vec<u8>)> {
    let metadata = fs::symlink_metadata(victim).expect("the victim exists");
    if metadata.is_file() {
        return vec![("<file>".to_owned(), fs::read(victim).expect("victim bytes"))];
    }
    let mut entries = Vec::new();
    for entry in fs::read_dir(victim).expect("list the victim") {
        let entry = entry.expect("entry");
        let name = entry.file_name().to_string_lossy().into_owned();
        let kind = entry.file_type().expect("type");
        let bytes = if kind.is_file() {
            fs::read(entry.path()).expect("file bytes")
        } else if kind.is_dir() {
            b"<dir>".to_vec()
        } else {
            b"<link>".to_vec()
        };
        entries.push((name, bytes));
    }
    entries.sort();
    entries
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

/// Bytes that are neither a Git directory nor a `gitdir:` file. Measured on
/// git 2.43: a child whose working directory holds one of these as its `.git`
/// exits `128` with `fatal: invalid gitfile format: <path>`, so a primitive
/// that runs a child in that directory fails with it and one that runs none
/// there does not notice.
const NOT_A_REPOSITORY: &[u8] = b"not a git repository\n";

/// A second repository holding the same objects as the fixture's base, for a
/// planted discovery link to land in: a clone, so a commit or a ref written
/// through the link names objects the victim really holds.
fn victim_clone(fixture: &Fixture, name: &str) -> PathBuf {
    let victim = fixture.root.join(name);
    let base = fixture.base.to_string_lossy().into_owned();
    let into = victim.to_string_lossy().into_owned();
    git(
        &fixture.root,
        &["clone", "-q", "--no-hardlinks", &base, &into],
    );
    victim
}

/// Every object the repository at `repo` holds, packed or loose.
fn all_objects(repo: &Path) -> String {
    git(
        repo,
        &[
            "cat-file",
            "--batch-all-objects",
            "--batch-check=%(objectname)",
        ],
    )
}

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

/// Drive `site`'s commit-tree funnel through `manager` with the managed base
/// exchanged at the `Before` hook for a link to `victim`, planted at the
/// spelling `base`, and return the refusal.
fn exchange_the_base_at_a_commit_tree_funnel(
    fixture: &Fixture,
    manager: &WorkspaceManager,
    base: &Path,
    site: ObjectSite,
    victim: &Path,
) -> UpstrokeError {
    let tree = git(&fixture.base, &["rev-parse", "HEAD^{tree}"]);
    let mut hooks = SubstituteAtBefore {
        site: EffectSiteId::Object(site),
        target: base.to_path_buf(),
        moved: fixture.root.join("base-moved-away"),
        victim: victim.to_path_buf(),
        file_link: false,
    };
    match site {
        ObjectSite::SnapshotCommitTree => {
            manager.snapshot_commit_tree(&mut hooks, &tree, &fixture.head)
        }
        _ => manager.candidate_commit_tree(&mut hooks, &tree, &fixture.head, "candidate"),
    }
    .expect_err("the in-funnel walk sees the exchanged base")
}

/// The refusal a commit-tree funnel owes a base exchanged at its `Before`
/// hook: its reason, and the base in the spelling `manager` holds — the one
/// the refusal is built from, whatever spelling `derive` was handed.
fn assert_the_refusal_names_the_held_base(
    label: &str,
    manager: &WorkspaceManager,
    error: &UpstrokeError,
) {
    let message = refusal_of(error);
    assert!(
        message.contains("the managed base is not a real directory")
            && message.contains(&manager.base().display().to_string()),
        "{label}: the refusal must name its reason and the base: {message}"
    );
}

/// A base handed to `derive` in its **8.3 spelling** is refused under the
/// canonical spelling the manager holds, and the assertion
/// `refs_and_intents::the_commit_tree_funnels_refuse_a_base_exchanged_at_the_before_hook`
/// makes holds for it. On the hosted `windows-latest` lane every fixture under
/// `TEMP` reaches `derive` through an 8.3 alias, because `TEMP` there is
/// `C:\Users\RUNNER~1\…`; this builds the case on purpose, so a lane whose
/// `TEMP` is spelled long runs it too.
///
/// The fixture's base and private root are re-spelled through
/// `GetShortPathNameW`, the call that produces aliases like `RUNNER~1`, and a
/// second manager is derived from the re-spelled pair, as `Fixture` derives
/// its own on that lane. Four assertions, in the order a failure reads:
///
/// 1. **The 8.3 spelling is not the canonical one.** 8.3 name creation is a
///    per-volume setting and is often off, and for a path none of whose
///    components has an 8.3 name `GetShortPathNameW` answers the long
///    spelling. Without this assertion, where that answer is the canonical
///    spelling byte for byte, the test still fails, at assertion 3, but later
///    and with a message that does not point at the volume; and where it
///    differs from the canonical spelling only in ASCII case, assertion 3
///    passes, because its `contains` is case-sensitive, and so does every
///    assertion after it: the test passes with nothing re-spelled but case.
///    So this fails first, naming the spellings, rather than passing or
///    skipping: a skip is counted like a pass in the suite's own totals. It
///    compares ignoring ASCII case, and must: with `!=`, a case-only answer
///    passes it and the test is green without the case it exists for. The
///    comparison is with the canonical spelling and not the fixture's,
///    because where `TEMP` is already an alias, as on the hosted lane, the
///    fixture's spelling is one too and re-spelling it need not change it.
/// 2. **`derive` holds the canonical spelling**, not the 8.3 one it was
///    handed.
/// 3. **The assertion `refs_and_intents::the_commit_tree_funnels_refuse_a_base_exchanged_at_the_before_hook`
///    made at `567c4b7f` fails here.** It is
///    the control, with the 8.3 spelling standing where the fixture's stood:
///    the refusal names its reason and does not carry that spelling.
/// 4. **The assertion it makes now passes here**, through the same helper.
#[cfg(windows)]
#[test]
fn a_base_derived_from_its_8dot3_spelling_is_refused_under_the_spelling_the_manager_holds() {
    for (site, label) in [
        (ObjectSite::SnapshotCommitTree, "snapshot"),
        (ObjectSite::CandidateCommitTree, "candidate"),
    ] {
        let fixture = Fixture::created(&format!("commit-tree-8dot3-base-{label}"));
        let canonical = strip_verbatim(fixture.base.canonicalize().expect("canonical base"));
        let base = short_spelling(&fixture.base);
        let private = short_spelling(&fixture.private);
        assert!(
            !base.as_os_str().eq_ignore_ascii_case(canonical.as_os_str()),
            "{label}: GetShortPathNameW answered {} for {}, which is its canonical spelling {} \
             but for ASCII case, so no component of it has an 8.3 alias and the case this test \
             exists for cannot be built on this volume; a pass would pin nothing \
             (`fsutil 8dot3name query <volume>` reports its setting)",
            base.display(),
            fixture.base.display(),
            canonical.display()
        );
        let manager = WorkspaceManager::derive(&base, &private, super::fixture::RUN_ID, "inc-1")
            .expect("derive the manager over the 8.3 spelling");
        assert_eq!(
            manager.base(),
            canonical.as_path(),
            "{label}: handed {}, derive must hold the canonical spelling",
            base.display()
        );

        let victim = victim_clone(&fixture, "victim-repo");
        let objects_before = all_objects(&victim);
        let error =
            exchange_the_base_at_a_commit_tree_funnel(&fixture, &manager, &base, site, &victim);
        let message = refusal_of(&error);
        assert!(
            !(message.contains("the managed base is not a real directory")
                && message.contains(&base.display().to_string())),
            "{label}: the fixture-spelling assertion holds for {}, so the refusal carries the \
             spelling derive was handed and this is not the case the test exists for: {message}",
            base.display()
        );
        assert_the_refusal_names_the_held_base(label, &manager, &error);
        assert_eq!(
            all_objects(&victim),
            objects_before,
            "{label}: no object was written into the repository the link named"
        );
    }
}

/// `path` as `GetShortPathNameW` spells it: each component that has an 8.3
/// alias by that alias, the rest as they are. A path with no alias on it comes
/// back unchanged rather than as an error, which is why the caller checks the
/// answer instead of trusting it.
#[cfg(windows)]
fn short_spelling(path: &Path) -> PathBuf {
    use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};

    use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `wide` is a live NUL-terminated UTF-16 path that outlives the
    // call, and a null buffer of length zero is the documented way to ask for
    // the length the answer needs, terminator included.
    let needed = unsafe { GetShortPathNameW(wide.as_ptr(), std::ptr::null_mut(), 0) };
    assert_ne!(
        needed,
        0,
        "GetShortPathNameW could not size the answer for {}: {}",
        path.display(),
        std::io::Error::last_os_error()
    );
    let mut short = vec![0_u16; usize::try_from(needed).expect("a u32 fits a usize")];
    // SAFETY: the same live path, and `short` holds the `needed` writable
    // UTF-16 units the length argument says it does.
    let written = unsafe { GetShortPathNameW(wide.as_ptr(), short.as_mut_ptr(), needed) };
    assert!(
        written != 0 && written < needed,
        "GetShortPathNameW wrote {written} units of a {needed}-unit buffer for {}: {}",
        path.display(),
        std::io::Error::last_os_error()
    );
    short.truncate(usize::try_from(written).expect("a u32 fits a usize"));
    PathBuf::from(std::ffi::OsString::from_wide(&short))
}

/// One substitution per Git repository-discovery path the table names for a
/// primitive, planted at the `Before` hook exactly as the walked cases are.
/// Generated from `every_primitive` and
/// [`WorkspaceManager::git_discovery_paths`], and the assertion is the
/// boundary [`GitWorkingDirectory`] states: the walk does **not** refuse
/// these paths. A path that moves under the walk fails here, and has to move
/// out of this half of the table with it.
///
/// The link is to a clone of the managed repository, so a primitive that
/// follows it fails or succeeds on a real repository rather than on rubble;
/// the assertion is about the refusal, and holds either way. `<slot>/.git` is
/// a file, and a symlink is what replaces a file, so those cases run on the
/// Unix legs and are counted as skipped on Windows.
#[test]
fn every_git_discovery_path_the_table_names_is_outside_the_walk() {
    let mut driven = 0_usize;
    let mut skipped = 0_usize;
    for primitive in every_primitive() {
        let count = SubstitutionCase::new(primitive).discovery_paths().len();
        for index in 0..count {
            let case = SubstitutionCase::new(primitive);
            let (target, _) = case.discovery_paths()[index].clone();
            let existing = fs::symlink_metadata(&target).ok().map(|m| m.file_type());
            let file_link = existing.is_some_and(|kind| kind.is_file());
            if file_link && cfg!(windows) {
                skipped += 1;
                continue;
            }
            let victim = victim_clone(&case.fixture, &format!("victim-{index}"));
            let mut hooks = SubstituteAtBefore {
                site: case.site,
                target: target.clone(),
                moved: case.fixture.root.join(format!("moved-away-{index}")),
                victim: victim.join(".git"),
                file_link,
            };

            if let Err(error) = case.run(&mut hooks) {
                let message = refusal_of(&error);
                assert!(
                    !(message.contains("symlink or reparse point")
                        && message.contains(&target.display().to_string())),
                    "{primitive:?}: the walk refused {}, which the table names as a path it \
                     does not cover: {message}",
                    target.display()
                );
            }
            driven += 1;
        }
    }
    // The pinned count: the managed base resolves to one path, the common
    // git dir, since that is what `<base>/.git` is; a slot checkout resolves
    // to two, its own `.git` and the common git dir. Four primitives name no
    // working directory, seven name the base alone (7), four a slot checkout
    // alone (8), and `VerifyWorktree` names both (2). The five `<slot>/.git`
    // paths are the file links, so they are the Windows skips.
    assert_eq!(
        (driven, skipped),
        if cfg!(windows) { (12, 5) } else { (17, 0) },
        "the table generated {driven} driven and {skipped} skipped cases; a working directory \
         added to or dropped from `Primitive::git_working_dirs` changes this number"
    );
}

/// The omission the table could not see: a primitive that acts through a Git
/// working directory the table does not name.
///
/// One cell per primitive and candidate directory. At the `Before` hook the
/// candidate's `.git` is renamed aside and replaced by [`NOT_A_REPOSITORY`],
/// so a Git child running there exits `128`; the table predicts the outcome
/// and the cell asserts it. A primitive that grows a Git child in a directory
/// `Primitive::git_working_dirs` does not name fails its "still succeeds"
/// cell, and one that stops running a child in a directory the table names
/// fails its "fails" cell.
///
/// **The managed base cannot be probed this way for a primitive that runs a
/// child in a slot checkout**, and those cells are skipped rather than
/// guessed: a linked worktree's git dir *is* `<base>/.git/worktrees/<name>`,
/// so renaming `<base>/.git` aside disables the slot's children too and the
/// probe cannot tell the two apart. Every other cell is driven.
#[test]
fn no_primitive_acts_through_a_git_working_directory_the_table_does_not_name() {
    let mut driven = 0_usize;
    let mut skipped = 0_usize;
    let mut absent = 0_usize;
    for primitive in every_primitive() {
        for candidate in Candidate::ALL {
            let case = SubstitutionCase::new(primitive);
            let sibling = case.sibling_checkout();
            let Some(target) = case.candidate_path(*candidate, sibling.as_deref()) else {
                absent += 1;
                continue;
            };
            let named = candidate.named_by(primitive);
            if *candidate == Candidate::ManagedBase
                && primitive
                    .git_working_dirs()
                    .contains(&GitWorkingDirectory::SlotCheckout)
            {
                skipped += 1;
                continue;
            }
            let mut hooks = PoisonAtBefore {
                site: case.site,
                target: target.clone(),
            };

            let outcome = case.run(&mut hooks);
            if named {
                assert!(
                    outcome.is_err(),
                    "{primitive:?}: the table names {candidate:?} as a working directory of its \
                     Git children, and a child cannot have run in {} with no repository there",
                    target.display()
                );
            } else {
                outcome.unwrap_or_else(|error| {
                    panic!(
                        "{primitive:?}: the table does not name {candidate:?}, so nothing this \
                         primitive does may depend on a repository at {}: {}",
                        target.display(),
                        refusal_of(&error)
                    )
                });
            }
            driven += 1;
        }
    }
    assert_eq!(
        (driven, skipped, absent),
        (78, 5, 13),
        "the matrix is sixteen primitives over {} candidates; a candidate or a working directory \
         added to or dropped from the table changes these numbers",
        Candidate::ALL.len()
    );
}

/// A directory a Git child of some funnel might run in: the two the table
/// names, and the ones it does not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Candidate {
    /// [`GitWorkingDirectory::ManagedBase`].
    ManagedBase,
    /// [`GitWorkingDirectory::SlotCheckout`], the case's own slot.
    SlotCheckout,
    /// Another slot's checkout: named by no primitive, and the shape a new
    /// funnel is likeliest to reach for.
    SiblingCheckout,
    /// `tasks/`, the slot's parent.
    SlotParent,
    /// The execution root.
    ExecutionRoot,
    /// The authorized private root.
    PrivateRoot,
}

impl Candidate {
    const ALL: &'static [Self] = &[
        Self::ManagedBase,
        Self::SlotCheckout,
        Self::SiblingCheckout,
        Self::SlotParent,
        Self::ExecutionRoot,
        Self::PrivateRoot,
    ];

    /// Whether `primitive`'s table names this candidate as a working
    /// directory of its Git children.
    fn named_by(self, primitive: Primitive) -> bool {
        let named = primitive.git_working_dirs();
        match self {
            Self::ManagedBase => named.contains(&GitWorkingDirectory::ManagedBase),
            Self::SlotCheckout => named.contains(&GitWorkingDirectory::SlotCheckout),
            Self::SiblingCheckout | Self::SlotParent | Self::ExecutionRoot | Self::PrivateRoot => {
                false
            }
        }
    }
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
        .remove_execution_root(&mut NoHooks)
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
            .remove_execution_root(&mut NoHooks)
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
// six hostile names are a strict subset of `HOSTILE_SLOT_NAMES` below and it
// drove one primitive of the eleven, which is the `bounded_grid` shape the
// grid test was written to replace. What it carried that the grid did not is
// the *legal* name — and that half is not redundant at all, so it has moved
// into the grid and now runs for every primitive rather than for
// `write_intent` alone.

/// The hostile slot names, one per **mechanism** by which a name escapes
/// containment or changes a command's meaning.
///
/// Kept as a table with its mechanism named so that hostility is a
/// distinct-value count rather than a claim in prose: two entries that
/// escape the same way are one test, and the count below is asserted.
const HOSTILE_SLOT_NAMES: &[(&str, &str)] = &[
    ("..", "the parent directory itself"),
    ("../escape", "traversal through a separator"),
    ("a/b", "a POSIX separator, so the name is two components"),
    ("a\\b", "a Windows separator, which POSIX-only checks miss"),
    (
        "-force",
        "a leading dash the Git commands would read as an option",
    ),
    ("", "empty, which collapses the path component away"),
    ("naïve", "non-ASCII, whose NFC/NFD forms are two names"),
    (
        ".",
        "the current directory, which aliases the namespace root",
    ),
];

/// Every public primitive **this scan can see** that turns a `&Slot` into a
/// path refuses a hostile name.
///
/// `a_slot_name_that_could_escape_the_root_refuses` exercises exactly one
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
/// `seen_fns > 30` check below is a floor that says the scan read something,
/// not a boundary that says it read everything, and §12 asks for the second.
///
/// So the claim is: *adding a primitive spelt the way the existing eleven are
/// spelt, without an arm here, fails this test by name.* Adding one spelt
/// otherwise does not, and no third census is being written to chase it — two
/// text censuses in this file have now been walked around three times between
/// them. The row records both invisible spellings.
#[test]
fn every_slot_taking_primitive_refuses_a_hostile_slot_name() {
    let fixture = Fixture::created("slot-grid");
    let manager = &fixture.manager;
    let head = fixture.head.clone();

    type Call<'a> = Box<dyn Fn(&Slot) -> Result<(), UpstrokeError> + 'a>;
    let primitives: Vec<(&str, Call<'_>)> = vec![
        (
            "write_intent",
            Box::new(|slot| manager.write_intent(&mut NoHooks, slot)),
        ),
        (
            "remove_intent",
            Box::new(|slot| manager.remove_intent(&mut NoHooks, slot)),
        ),
        (
            "add_worktree",
            Box::new(|slot| manager.add_worktree(&mut NoHooks, slot, &head).map(drop)),
        ),
        (
            "verify_worktree",
            Box::new(|slot| {
                manager
                    .verify_worktree(&mut NoHooks, slot, &Quiescence::AtBase(head.clone()))
                    .map(drop)
            }),
        ),
        (
            "remove_worktree",
            Box::new(|slot| manager.remove_worktree(&mut NoHooks, slot)),
        ),
        (
            "remove_worktree_proving",
            Box::new(|slot| {
                manager
                    .remove_worktree_proving(&mut NoHooks, slot, WriterProof::NoWriterAlive)
                    .map(drop)
            }),
        ),
        (
            "candidate_stage",
            Box::new(|slot| manager.candidate_stage(&mut NoHooks, slot, &[])),
        ),
        (
            "candidate_write_tree",
            Box::new(|slot| manager.candidate_write_tree(&mut NoHooks, slot).map(drop)),
        ),
        (
            "proposal_cherry_pick",
            Box::new(|slot| {
                manager
                    .proposal_cherry_pick(&mut NoHooks, slot, &fixture.side)
                    .map(drop)
            }),
        ),
        (
            "repair_materialize",
            Box::new(|slot| {
                manager
                    .repair_materialize(&mut NoHooks, slot, &fixture.side)
                    .map(drop)
            }),
        ),
        (
            "changed_paths",
            Box::new(|slot| manager.changed_paths(slot, &head).map(drop)),
        ),
        (
            "changed_paths_pausing",
            Box::new(|slot| {
                manager
                    .changed_paths_pausing(&mut NoHooks, slot, &head)
                    .map(drop)
            }),
        ),
        (
            "candidate_diff",
            Box::new(|slot| manager.candidate_diff(slot, &head, &head).map(drop)),
        ),
        (
            "proposal_state",
            Box::new(|slot| manager.proposal_state(slot, &head).map(drop)),
        ),
        (
            "proposal_state_pausing",
            Box::new(|slot| {
                manager
                    .proposal_state_pausing(&mut NoHooks, slot, &head)
                    .map(drop)
            }),
        ),
        (
            "unresolved_conflicts",
            Box::new(|slot| manager.unresolved_conflicts(slot).map(drop)),
        ),
        (
            "resolution_manifest",
            Box::new(|slot| manager.resolution_manifest(slot).map(drop)),
        ),
        (
            "resolved_conflicts",
            Box::new(|slot| manager.resolved_conflicts(slot).map(drop)),
        ),
        (
            "kept_instances",
            Box::new(|slot| manager.kept_instances(&mut NoHooks, slot).map(drop)),
        ),
    ];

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
        "the grid must be this module's slot-taking fallible `pub fn`s, derived from its \
             signatures — a primitive with no arm here is one nothing refuses for"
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

/// The names of this module's `pub fn`s **spelt** `slot: &Slot` and
/// `-> Result<` — matched in the source rather than listed, and matched by
/// spelling rather than derived, which is the limit
/// `every_slot_taking_primitive_refuses_a_hostile_slot_name` states in full.
///
/// `slot_path` and `intent_path` are deliberately not in this set: they
/// return a `PathBuf` infallibly and are path arithmetic, which is why the
/// predicate is "returns a `Result`" rather than "mentions a `Slot`".
fn slot_taking_fallible_primitives() -> BTreeSet<String> {
    let source = fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/workspace_manager.rs"),
    )
    .expect("read this module's source");
    let (names, seen_fns) = slot_taking_fallible_primitives_in(&source);
    // The domain, asserted rather than assumed: the scan read this module's
    // signatures and not nothing.
    assert!(
        seen_fns > 30,
        "the scan read this module's signatures rather than nothing: {seen_fns}"
    );
    names
}

/// The scan itself, over text rather than over a path, so
/// [`refs_and_intents::the_slot_primitive_scan_reads_code_and_never_prose`] can inject a
/// violation into it. Returns the names and how many `pub fn`s were examined.
fn slot_taking_fallible_primitives_in(source: &str) -> (BTreeSet<String>, usize) {
    // **Comments and string literals blanked first** (§12: "a census of Rust
    // structure blanks comments and string … literals before counting"; and
    // `PR4-CENSUS-COMMENT-ORACLE`, the standing row for a census that counted
    // a doc comment). Every needle here is code — `pub fn`, `slot: &Slot`,
    // `-> Result<` — so a signature written inside a block comment or a raw
    // string is prose and not a method of this module. The blanker is
    // `crate::effects`', the one in the tree, which carries its own proof;
    // this census does not write a second (`PR5D-VISIBILITY-CHECK-DUPLICATED`
    // is the standing row for a parser written twice).
    let blanked = crate::effects::blank_comments_and_strings(source);
    let mut names = BTreeSet::new();
    let mut seen_fns = 0_usize;
    for chunk in blanked.split("\n    pub fn ").skip(1) {
        seen_fns += 1;
        let Some((signature, _)) = chunk.split_once('{') else {
            continue;
        };
        let Some(name) = signature.split(['(', '<']).next() else {
            continue;
        };
        if signature.contains("slot: &Slot") && signature.contains("-> Result<") {
            names.insert(name.to_owned());
        }
    }
    (names, seen_fns)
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

/// An integration ref at the fixture's head, beside a sibling task whose
/// registration is torn the way a killed `git worktree add` leaves it, so the
/// publishability re-check's list fails until something mends it. Returns the
/// ref's name and the registration's administrative directory.
fn an_integration_ref_beside_a_torn_registration(fixture: &Fixture) -> (&'static str, PathBuf) {
    let name = "refs/upstroke/runs/run-1/integration";
    fixture
        .manager
        .create_ref_zero_old(
            &mut NoHooks,
            RefSite::CreateIntegration,
            name,
            &fixture.head,
        )
        .expect("create");
    let sibling = fixture.add_task(&mut NoHooks, "sibling", 1);
    let admin = tear_registration(&fixture.manager, &fixture.manager.slot_path(&sibling));
    (name, admin)
}

/// One function of this module's production code, as the hooks-routing census
/// reads it: whether its signature takes hooks, whether its body names a wait
/// that sleeps by default, and the names its body calls.
struct RoutingRead {
    name: String,
    takes_hooks: bool,
    names_a_sleeping_wait: bool,
    calls: BTreeSet<String>,
}

fn is_identifier_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Whether `code` names the identifier `word` as a whole word.
fn names_word(code: &str, word: &str) -> bool {
    code.match_indices(word).any(|(at, _)| {
        let before = code[..at].bytes().next_back();
        let after = code[at + word.len()..].bytes().next();
        !before.is_some_and(is_identifier_byte) && !after.is_some_and(is_identifier_byte)
    })
}

/// Every identifier in `body` that is called: followed, past whitespace and
/// any turbofish, by `(`.
fn called_names(body: &str) -> BTreeSet<String> {
    let bytes = body.as_bytes();
    let mut called = BTreeSet::new();
    let mut at = 0;
    while at < bytes.len() {
        if !is_identifier_byte(bytes[at]) || (at > 0 && is_identifier_byte(bytes[at - 1])) {
            at += 1;
            continue;
        }
        let start = at;
        while at < bytes.len() && is_identifier_byte(bytes[at]) {
            at += 1;
        }
        let mut next = at;
        if body[next..].starts_with("::<") {
            let mut depth = 0_usize;
            while next < bytes.len() {
                match bytes[next] {
                    b'<' => depth += 1,
                    b'>' => {
                        depth -= 1;
                        if depth == 0 {
                            next += 1;
                            break;
                        }
                    }
                    _ => {}
                }
                next += 1;
            }
        }
        while next < bytes.len() && bytes[next].is_ascii_whitespace() {
            next += 1;
        }
        if bytes.get(next) == Some(&b'(') {
            called.insert(body[start..at].to_owned());
        }
    }
    called
}

/// Every `fn` item with a body in `code`, which comments, strings and
/// test-only items have already been blanked out of. A nested `fn` is read
/// on its own, and its body is also part of the body that holds it.
fn routing_reads(code: &str) -> Vec<RoutingRead> {
    let bytes = code.as_bytes();
    let mut reads = Vec::new();
    for (start, _) in code.match_indices("fn ") {
        if start > 0 && is_identifier_byte(bytes[start - 1]) {
            continue;
        }
        let after = start + "fn ".len();
        let name: String = code[after..]
            .trim_start()
            .chars()
            .take_while(|character| character.is_ascii_alphanumeric() || *character == '_')
            .collect();
        if name.is_empty() {
            continue;
        }
        let mut depth = 0_i32;
        let mut open = None;
        for (at, byte) in bytes.iter().enumerate().skip(after) {
            match byte {
                b'(' => depth += 1,
                b')' => depth -= 1,
                b'{' if depth == 0 => {
                    open = Some(at);
                    break;
                }
                b';' if depth == 0 => break,
                _ => {}
            }
        }
        let Some(open) = open else {
            continue;
        };
        let mut braces = 0_usize;
        let mut close = None;
        for (at, byte) in bytes.iter().enumerate().skip(open) {
            match byte {
                b'{' => braces += 1,
                b'}' => {
                    braces -= 1;
                    if braces == 0 {
                        close = Some(at);
                        break;
                    }
                }
                _ => {}
            }
        }
        let close = close.unwrap_or_else(|| panic!("the body of `fn {name}` closes"));
        let (signature, body) = (&code[start..open], &code[open..=close]);
        reads.push(RoutingRead {
            name,
            takes_hooks: signature.contains("EffectHooks"),
            names_a_sleeping_wait: names_word(body, "sleep_for") || names_word(body, "NoHooks"),
            calls: called_names(body),
        });
    }
    reads
}

/// What the hooks-routing census found: the functions that take hooks and
/// reach a wait that sleeps by default, the names that reach one, the names
/// that take hooks, and how many functions it read.
struct RoutingCensus {
    violations: BTreeSet<String>,
    sleeping: BTreeSet<String>,
    hooked: BTreeSet<String>,
    read: usize,
}

/// The hooks-routing census over `sources`, copies of this module's files.
///
/// A wait that sleeps by default is `sleep_for`, the wait an access made with
/// no hooks sleeps by, or [`NoHooks`], whose wait is that default. A function
/// reaches one when its body names either or calls, by name, a function that
/// reaches one. A function that takes hooks and reaches one drops them: the
/// waits of that access sleep on the caller's thread whatever hooks the caller
/// passed, which on the topology coordinator is a sleep on its thread (CAS-1,
/// the record's §9.21). [`EffectHooks::registry_pause`] is not read as one: it
/// is the seam itself, the wait a routed access asks of the caller's hooks,
/// and its default is what a caller that is not the coordinator chooses.
///
/// **What it cannot see.** Calls are matched by name, so a call of another
/// type's method spelt like one that reaches a sleeping wait reads as one; and
/// a wait reached through a function value, a trait object, a closure handed
/// in from outside these files, or hooks of another type a function builds
/// for itself, is not seen at all. It reads this module's files and no other:
/// an engine call site that has hooks and calls a hook-less function is the
/// sibling sweep's (§9.21), not this census's.
fn hooks_routing_census(sources: &[&str]) -> RoutingCensus {
    let reads: Vec<RoutingRead> = sources
        .iter()
        .flat_map(|source| {
            routing_reads(&crate::effects::production_code(
                &source.replace("\r\n", "\n"),
            ))
        })
        .filter(|read| read.name != "registry_pause")
        .collect();
    let mut sleeping: BTreeSet<String> = std::iter::once("sleep_for".to_owned())
        .chain(
            reads
                .iter()
                .filter(|read| read.names_a_sleeping_wait)
                .map(|read| read.name.clone()),
        )
        .collect();
    loop {
        let reached: Vec<String> = reads
            .iter()
            .filter(|read| !sleeping.contains(&read.name))
            .filter(|read| read.calls.iter().any(|called| sleeping.contains(called)))
            .map(|read| read.name.clone())
            .collect();
        if reached.is_empty() {
            break;
        }
        sleeping.extend(reached);
    }
    let violations = reads
        .iter()
        .filter(|read| read.takes_hooks)
        .filter(|read| {
            read.names_a_sleeping_wait || read.calls.iter().any(|called| sleeping.contains(called))
        })
        .map(|read| read.name.clone())
        .collect();
    let hooked = reads
        .iter()
        .filter(|read| read.takes_hooks)
        .map(|read| read.name.clone())
        .collect();
    RoutingCensus {
        violations,
        sleeping,
        hooked,
        read: reads.len(),
    }
}

/// The path under `src/` of this module's child `name`, built from path
/// components: `workspace_manager/<name>.rs`.
fn child_module_path(name: &str) -> PathBuf {
    Path::new("workspace_manager")
        .join(name)
        .with_extension("rs")
}

/// This module's production files, `src/workspace_manager.rs` and every child
/// it declares outside a test-only item, as `(path under src/, text)`.
fn this_modules_sources() -> Vec<(PathBuf, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let parent_file = PathBuf::from("workspace_manager.rs");
    let parent = fs::read_to_string(root.join(&parent_file))
        .expect("this module's source")
        .replace("\r\n", "\n");
    let code = crate::effects::production_code(&parent);
    let children: BTreeSet<String> = code
        .match_indices("mod ")
        .filter(|(at, _)| {
            !code[..*at]
                .bytes()
                .next_back()
                .is_some_and(is_identifier_byte)
        })
        .filter_map(|(at, _)| {
            let rest = &code[at + "mod ".len()..];
            let name: String = rest
                .chars()
                .take_while(|character| character.is_ascii_alphanumeric() || *character == '_')
                .collect();
            (!name.is_empty() && rest[name.len()..].trim_start().starts_with(';')).then_some(name)
        })
        .collect();
    std::iter::once((parent_file, parent))
        .chain(children.into_iter().map(|child| {
            let file = child_module_path(&child);
            let text = fs::read_to_string(root.join(&file))
                .unwrap_or_else(|error| panic!("the declared child {}: {error}", file.display()));
            (file, text)
        }))
        .collect()
}

fn null_new_value_refuses_and_raw_git_would_not(fixture: &Fixture) {
    let existing = "refs/upstroke/runs/run-1/integration";
    let absent = "refs/upstroke/runs/run-1/candidates/kalpha/1";
    fixture
        .manager
        .create_ref_zero_old(
            &mut NoHooks,
            RefSite::CreateIntegration,
            existing,
            &fixture.head,
        )
        .expect("create");

    for null in ["0".repeat(40), "0".repeat(64)] {
        let message = refusal_of(
            &fixture
                .manager
                .compare_and_swap_ref(
                    &mut NoHooks,
                    RefSite::CompareAndSwapIntegration,
                    existing,
                    &fixture.head,
                    &null,
                )
                .expect_err("a null new value refuses the swap"),
        );
        assert!(
            message.contains("null object id") && message.contains("must not exist afterwards"),
            "the refusal must name its reason: {message}"
        );
        assert_eq!(
            fixture
                .manager
                .direct_ref_target(existing)
                .expect("read")
                .as_deref(),
            Some(fixture.head.as_str()),
            "and the ref is still there"
        );

        let message = refusal_of(
            &fixture
                .manager
                .create_ref_zero_old(&mut NoHooks, RefSite::CreateCandidates, absent, &null)
                .expect_err("a null new value refuses the create"),
        );
        assert!(
            message.contains("null object id"),
            "the refusal must name its reason: {message}"
        );
        assert_eq!(
            fixture.manager.direct_ref_target(absent).expect("read"),
            None,
            "and nothing was created"
        );
    }

    // The measurement the refusals are derived from, in this repository's
    // own format: raw Git deletes through the swap when the old value
    // matches, and creates nothing through the create when the ref is
    // absent, exiting 0 both times.
    let null = "0".repeat(fixture.head.len());
    let raw = git_out(
        &fixture.base,
        &["update-ref", "--no-deref", existing, &null, &fixture.head],
    );
    assert!(
        raw.status.success()
            && fixture
                .manager
                .direct_ref_target(existing)
                .expect("read")
                .is_none(),
        "raw `git update-ref <ref> <null> <old>` deletes when the old value matches; that is why \
         the primitive refuses it"
    );
    let raw = git_out(
        &fixture.base,
        &["update-ref", "--no-deref", absent, &null, ""],
    );
    assert!(
        raw.status.success()
            && fixture
                .manager
                .direct_ref_target(absent)
                .expect("read")
                .is_none(),
        "raw `git update-ref <ref> <null> \"\"` exits 0 and creates nothing; that is why the \
         primitive refuses it"
    );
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

/// Git's enumeration dies on the registration at `admin`, whose `commondir`
/// holds no bytes.
///
/// Read by that signature — a read of no bytes, and a message naming the file
/// — and never by the word the platform renders for the errno nothing set:
/// glibc prints `Success` and macOS `Undefined error: 0` for this same failure
/// (`PR5-RD-002`), so a check on either word misses the other platform.
fn assert_enumeration_dies_on(fixture: &Fixture, admin: &Path) {
    assert_eq!(
        fs::metadata(admin.join("commondir"))
            .expect("the torn commondir")
            .len(),
        0,
        "the read Git fails is a read of no bytes"
    );
    let message = refusal_of(
        &fixture
            .manager
            .worktree_records()
            .expect_err("Git's enumeration dies on a zero-length commondir"),
    );
    let name = admin
        .file_name()
        .expect("an administrative directory has a name")
        .to_string_lossy()
        .into_owned();
    assert!(
        message.contains(&name) && message.contains("commondir"),
        "the enumeration dies on {name}'s commondir: {message}"
    );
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

/// **The fail-closed half, pinned so that no later simplification turns the
/// repair fail-open:** a torn registration that no intent of this execution
/// root names is never removed, skipped, scanned around or read as absent, and
/// the reclaim refuses on Git's enumeration of it — the same refusal whichever
/// order the reclaim removes worktrees and intents in.
///
/// Two shapes, each torn the way a killed `git worktree add` tears it: the
/// user's own linked worktree outside the execution root, and a checkout in
/// one of this root's slot namespaces that no intent names. The forced
/// removal repairs only an administrative directory it has bound to the slot
/// being removed, and an intent's removal only one bound to a slot another
/// intent names (`PR5-RD-002-ENGINE-RECLAIM-LOOPS`), so neither is the
/// reclaim's: both are left byte for byte, with their checkouts, and the
/// reclaim's one intent outlives the refusal. The path reaches Git as the
/// bytes it is, so a scratch root whose name no UTF-8 spells tears the
/// registration of the checkout the test names and not of another.
#[test]
fn a_torn_registration_no_intent_names_still_refuses_the_reclaim() {
    for shape in ["foreign", "unintended"] {
        let fixture = Fixture::created(&format!("torn-unproved-{shape}"));
        let alpha = fixture.add_task(&mut NoHooks, "alpha", 1);
        let torn = if shape == "foreign" {
            fixture.root.join("user-worktree")
        } else {
            fixture.manager.slot_path(&fixture.task("charlie", 1))
        };
        git_os(
            &fixture.base,
            &[
                OsStr::new("worktree"),
                OsStr::new("add"),
                OsStr::new("-q"),
                OsStr::new("--detach"),
                torn.as_os_str(),
                OsStr::new(&fixture.head),
            ],
        );
        let admin = tear_registration(&fixture.manager, &torn);
        assert_enumeration_dies_on(&fixture, &admin);
        let admin_before = tree_bytes(&admin);
        let checkout_before = tree_bytes(&torn);

        let message = refusal_of(
            &fixture
                .manager
                .reclaim_intents(&mut NoHooks)
                .expect_err("a torn registration no intent names refuses the reclaim"),
        );
        assert!(
            message.contains("commondir"),
            "{shape}: the refusal is Git's enumeration dying on the torn registration: {message}"
        );
        assert_eq!(
            tree_bytes(&admin),
            admin_before,
            "{shape}: the torn registration is untouched"
        );
        assert_eq!(
            tree_bytes(&torn),
            checkout_before,
            "{shape}: and so is its checkout"
        );
        assert!(
            fixture.manager.intent_path(&alpha).exists(),
            "{shape}: the refusal comes before the reclaim removes its intent"
        );
        assert_enumeration_dies_on(&fixture, &admin);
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

/// `target` relative to `from`, both canonicalised: `..` up to the common
/// ancestor, then down. What Git 2.48's `worktree.useRelativePaths` writes.
fn relative_from(from: &Path, target: &Path) -> PathBuf {
    let from = fs::canonicalize(from).expect("from exists");
    let target = fs::canonicalize(target).expect("target exists");
    let mut from = from.components().peekable();
    let mut target = target.components().peekable();
    while from.peek().is_some() && from.peek() == target.peek() {
        from.next();
        target.next();
    }
    let mut relative = PathBuf::new();
    for _ in from {
        relative.push("..");
    }
    for component in target {
        relative.push(component);
    }
    relative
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

/// One entry of a [`tree_bytes`] snapshot: what the name is, and its content.
#[derive(Debug, Clone, PartialEq, Eq)]
enum TreeEntry {
    /// A directory, recorded so a deleted empty one is a difference.
    Dir,
    /// A regular file and its bytes.
    File(Vec<u8>),
    /// A symbolic link or junction and its target, never followed.
    Link(PathBuf),
}

/// Everything under `root`, by path relative to it: every directory, every
/// regular file with its bytes, every symbolic link or junction with its target. Nothing
/// is followed, so replacing a file with a link to equal bytes is a
/// difference, and so is a deleted empty directory.
impl WorkspaceManager {
    /// The binding the plain funnel makes: `revalidate_removal_proving` under
    /// `WriterProof::Unknown`, its admin directory alone.
    fn revalidate_removal(&self, target: &Path) -> Result<Option<PathBuf>, UpstrokeError> {
        self.revalidate_removal_proving(target, WriterProof::Unknown)
            .map(|binding| binding.admin)
    }
}

fn tree_bytes(root: &Path) -> std::collections::BTreeMap<PathBuf, TreeEntry> {
    fn walk(root: &Path, dir: &Path, out: &mut std::collections::BTreeMap<PathBuf, TreeEntry>) {
        for entry in fs::read_dir(dir).expect("list a directory the test created") {
            let path = entry.expect("a directory entry").path();
            let relative = path
                .strip_prefix(root)
                .expect("an entry is under its root")
                .to_path_buf();
            let metadata = fs::symlink_metadata(&path).expect("entry metadata");
            if is_reparse_point(&metadata) {
                out.insert(
                    relative,
                    TreeEntry::Link(fs::read_link(&path).expect("read a link's target")),
                );
            } else if metadata.is_dir() {
                out.insert(relative, TreeEntry::Dir);
                walk(root, &path, out);
            } else {
                out.insert(
                    relative,
                    TreeEntry::File(fs::read(&path).expect("read an entry")),
                );
            }
        }
    }
    let mut out = std::collections::BTreeMap::new();
    // Only an actual not-found is an absent tree, which the empty map records
    // as a difference from a present one; any other failure is the test's.
    match fs::symlink_metadata(root) {
        Ok(metadata) if metadata.is_dir() && !is_reparse_point(&metadata) => {
            out.insert(PathBuf::new(), TreeEntry::Dir);
            walk(root, root, &mut out);
        }
        Ok(_) => panic!("{} is not a directory", root.display()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => panic!("{}: {error}", root.display()),
    }
    out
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

/// An integration snapshot **creates no object**, and two snapshot names in
/// one repository are two live checkouts (`PR5-CONF-007`, `PR5-CONF-008`).
///
/// One function, two clauses of `workspace_candidates`, and neither had a
/// witness — both mutations survived the whole suite:
///
/// * make the `SnapshotInput::Commit` arm fabricate an ephemeral commit and
///   return it as the head, against "integration snapshots check out the
///   proposal or head commit and **create no object**";
/// * ignore the supplied `SnapshotName`, derive one slot from the judged
///   tree and hand back the existing checkout on later calls, against "one
///   snapshot for the gate set and one fresh snapshot per reviewer, **never
///   reused across roles or attempts**".
///
/// The measured cause was the same for both: `SnapshotInput::Commit` and
/// `SnapshotName::review` were **constructed nowhere in the crate**, and
/// `add_snapshot`'s two callers each used a separate fixture, so no fixture
/// ever held two snapshots alive at once. The recorded carry justification
/// said a second live request needed orchestration "PR5's scope stops
/// before"; it is two calls in one fixture, and here they are.
/// `review-common`'s standing ruling is the general form: *"'No production
/// caller' has a shelf life of one slice."*
///
/// The two axes are the *input variant* and the *name*, and this test is one
/// test rather than two because the surviving pair is one function: every
/// other `add_snapshot` call in the tree holds both constant at
/// `Tree`/`gates(0, 1, 1)`.
/// PR11's registry lock (the working record's R-X). Threads add and remove
/// snapshots through their own clones of one manager, as the coordinator's
/// pipelines do beside its task and staging worktrees: every removal prunes the
/// repository's registry and every funnel enumerates it, and Git 2.43's registry
/// is not safe against itself (`git worktree add` raced by `prune` or `list`
/// fails, measured in the record's §8), so the lock is what keeps every cycle
/// here from failing.
///
/// **Since #329 its accesses wait to the production deadline** (#329's record,
/// §9.31, B14). Under the tolerant registry access they race each other's
/// registry writes and are attempted again, and one attempt the platform
/// makes slow must not spend the test build's 500 ms first.
#[test]
fn concurrent_snapshot_adds_and_removals_on_one_repository_never_fail() {
    const THREADS: u32 = 4;
    const ROUNDS: u32 = 30;

    let fixture = Fixture::created("registry-lock");
    let _deadline = super::RegistryDeadline::hold(
        fixture.manager.common_git_dir(),
        PRODUCTION_REGISTRY_DEADLINE,
    );
    let failures: Vec<String> = std::thread::scope(|scope| {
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
            .flat_map(|worker| worker.join().expect("a worker thread"))
            .collect()
    });
    assert!(
        failures.is_empty(),
        "{} of {} add/remove cycles failed: {failures:#?}",
        failures.len(),
        THREADS * ROUNDS
    );
    assert!(
        fixture.manager.intents().expect("intents").is_empty(),
        "every snapshot went with its intent"
    );
    assert_eq!(
        fixture
            .manager
            .worktree_records()
            .expect("the registry enumerates")
            .len(),
        1,
        "only the base checkout is still registered"
    );
}

/// R7 (#329's record, §9.14): a sibling snapshot whose checkout cannot be read,
/// as a Windows checkout whose deletion is pending cannot. On `test (winguest)`
/// the test above failed once, "adding k3-g0-a16-gates: failed to read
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

/// A snapshot of task `key` beside the one a witness adds, through the
/// production funnels: its checkout path.
#[cfg(unix)]
fn a_sibling_snapshot(fixture: &Fixture, key: u32) -> PathBuf {
    fixture
        .manager
        .add_snapshot(
            &mut NoHooks,
            &SnapshotName::gates(key, 0, 1),
            &SnapshotInput::Commit(oid(&fixture.head)),
        )
        .expect("the sibling snapshot")
        .path()
        .to_path_buf()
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

/// Review round 4's `R4-REG-1` (the PR11 record, §13): `LinkedChild::spawn`
/// started the reader of the child's stdout before anything owned the child, so
/// a reader thread the system could not create unwound past a bare
/// `std::process::Child`, whose drop neither kills nor reaps, and the child
/// outlived its failed constructor. The reader is refused for real here -- its
/// builder asks for a stack no address space can map, so the thread's creation
/// fails in the OS (`pthread_create` answers `EAGAIN`) -- and the constructor must
/// unwind through the owner's drop, leaving nothing under the child's pid, not
/// even a zombie. The child is given a name no test has, so it runs nothing and
/// leaves nothing of its own. Unix, because what answers for a pid is
/// `fixture::process_exists`; the construction is the same code on Windows.
#[cfg(unix)]
#[test]
fn a_linked_child_whose_reader_cannot_be_started_is_killed_and_reaped() {
    const NO_SUCH_TEST: &str = "workspace_manager::tests::no_test_is_named_this";
    let scratch = scratch("linked-reader-refused");
    let stderr = scratch.path().join("stderr.log");
    let asked = std::cell::Cell::new(None);
    let refusal = panic_message(|| {
        drop(super::fixture::LinkedChild::spawn_with(
            NO_SUCH_TEST,
            &[],
            &stderr,
            |pid| {
                asked.set(Some(pid));
                crate::agent::proc::test_support::readiness::unstartable_reader()
            },
        ));
    });
    let pid = asked
        .get()
        .expect("the constructor spawned its child and asked for the child's reader");
    let refusal = refusal.unwrap_or_else(|| {
        panic!("the linked child {pid} was constructed although its reader could not be started")
    });
    let state = std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .ok()
        .and_then(|stat| {
            stat.rsplit_once(") ")
                .and_then(|(_, rest)| rest.split(' ').next().map(str::to_owned))
        })
        .map_or_else(String::new, |state| format!(" (its state: {state})"));
    assert!(
        !super::fixture::process_exists(pid),
        "the linked child {pid} outlived its failed constructor, neither killed nor reaped{state}; \
         the constructor failed with: {refusal}"
    );
}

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

    let snapshot = fixture
        .manager
        .add_snapshot(
            &mut NoHooks,
            &SnapshotName::gates(0, 1, 1),
            &SnapshotInput::Tree {
                tree: oid(&judged_tree),
                parent: oid(&other_commit),
            },
        )
        .expect("the judged tree is a tree of this repository");

    // The fixture pins `core.autocrlf=false` and `core.eol=lf`, so the bytes
    // checked out are the bytes committed on every platform and this
    // comparison is about which blob, not about line endings.
    assert_eq!(
        fs::read_to_string(snapshot.path().join("replaced.txt")).expect("the checkout"),
        "A\n",
        "the snapshot materialises the judged tree, not the object replacing it"
    );
    let recorded = git(
        &fixture.base,
        &["cat-file", "commit", snapshot.head().as_str()],
    );
    assert!(
        recorded.contains(&format!("tree {judged_tree}")),
        "the ephemeral commit records the judged tree: {recorded}"
    );

    fixture
        .manager
        .remove_snapshot(&mut NoHooks, &snapshot)
        .expect("Snapshot.Remove + Snapshot.RemoveIntent");
}

/// A base that does not carry [`NO_REPLACEMENT_OBJECTS`] **and carries no other
/// ambient control over `refs/replace/*` either**, so a role process composed
/// from it cannot pass by inheriting one.
///
/// `HostEnvironment::from_process` is the production base and `HostRunner::run`
/// clears the ambient environment before installing what `compose` returned; a
/// suite that took the process environment unfiltered would be asserting about
/// whatever the machine running it happened to export.
///
/// **Removing one name was not enough, and that is round 3's blocking finding**
/// (PR #271). Until now this filtered `GIT_NO_REPLACE_OBJECTS` out of
/// `std::env::vars_os()` and passed everything else through, so mutating
/// `HostRunner::run` to discard the pair from the composed environment exited
/// `101` normally and **`0`** under `GIT_CONFIG_COUNT=1
/// GIT_CONFIG_KEY_0=core.useReplaceRefs GIT_CONFIG_VALUE_0=false` -- measured,
/// all seven non-ignored `replacement` tests green against unrepaired code. The
/// base is now [`environment_without_ambient_replacement_controls`] with that
/// one pair taken out of it, which is the enumeration; the measurement that
/// does not depend on the enumeration is
/// [`assert_a_role_process_sees_replacements`].
fn base_without_replacement_isolation() -> HostEnvironment {
    let case = KeyCase::current();
    let base: Vec<(OsString, OsString)> = environment_without_ambient_replacement_controls()
        .into_iter()
        .filter(|(key, _)| !case.same_key(key, std::ffi::OsStr::new(NO_REPLACEMENT_OBJECTS.0)))
        .collect();
    HostEnvironment::with_base(base, case)
}

/// Refuse to measure the role-process path through a runner whose own role
/// processes cannot see a replacement in the first place.
///
/// [`assert_replacement_controls_pinned`] answers for *this* process, and this
/// process is not where the claim lives: `HostRunner::run` calls `env_clear`
/// and installs what `compose` returned, so the only environment a role process
/// has is the composed one, less the work-tree context the runner sheds in a
/// work tree the engine made, the four selectors, and with a relative
/// `GIT_COMMON_DIR` given as the absolute path it names at the started
/// checkout. This probe is that exact runner --
/// [`base_without_replacement_isolation`], read as [`ObjectGraph::AsReplaced`],
/// which is the one setting that makes `compose` leave the pair off -- run over
/// a throwaway repository carrying a replacement. It must read the
/// **replacing** object. If it reads the recorded one, replacements are dead in
/// the composed environment and the witness below would read the judged tree
/// whatever production did.
///
/// This is the half that depends on no list of names: an eighteenth mechanism
/// costs this panic rather than a silent pass.
fn assert_a_role_process_sees_replacements(tag: &str) {
    let tree = scratch(&format!("role-replacement-live-{tag}"));
    let root = tree.path();
    let repo = root.join("repo");
    create_dir(&repo);
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["config", "user.email", "tests@upstroke.local"]);
    git(&repo, &["config", "user.name", "upstroke tests"]);
    git(&repo, &["config", "core.autocrlf", "false"]);
    git(&repo, &["config", "core.eol", "lf"]);

    write_file(&repo.join("probe.txt"), b"recorded\n");
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "recorded"]);
    let recorded = git(&repo, &["rev-parse", "HEAD"]);

    write_file(&repo.join("probe.txt"), b"replacing\n");
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "replacing"]);
    git(&repo, &["replace", &recorded, "HEAD"]);
    assert_eq!(
        git(
            &repo,
            &["for-each-ref", "--format=%(refname)", "refs/replace/"]
        ),
        format!("refs/replace/{recorded}"),
        "`{tag}`: `git replace` did not write under `refs/replace/`, so this \
         probe would answer a question it was not asked"
    );

    let runner = HostRunner::new()
        .with_environment(base_without_replacement_isolation().reading(ObjectGraph::AsReplaced));
    let shown = gate_in(&runner, &repo, &["show", &format!("{recorded}:probe.txt")]);
    assert_eq!(
        shown.stdout,
        "replacing\n",
        "`{tag}`: a role process composed from this base does not honour \
         `refs/replace/*` at all, so the witness below would read the judged \
         tree whatever production installed. The enumerated controls this \
         process carries are {:?}; if none of them explains this, the \
         enumeration is missing a mechanism and closing it is the fix",
        ambient_replacement_controls()
    );
}

/// One `git` gate, run through the production runner in `workspace`.
fn gate_in(runner: &HostRunner, workspace: &Path, args: &[&str]) -> ProcessOutput {
    let request = crate::runner::gate_request(
        CommandSpec {
            program: "git".to_owned(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            env: Vec::new(),
            stdin: Vec::new(),
            settings_file: None,
        },
        workspace.to_path_buf(),
        std::time::Duration::from_secs(120),
        InvocationId::attempt(
            TaskKey(0),
            GenerationId(0),
            AttemptNumber(1),
            AttemptRole::Gate(0),
            0,
        ),
    );
    let output = runner.run_blocking(&request).expect("the gate ran");
    assert_eq!(
        output.code,
        Some(0),
        "git {args:?} in {}: {output:?}",
        workspace.display()
    );
    output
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

    let snapshot = fixture
        .manager
        .add_snapshot(
            &mut NoHooks,
            &SnapshotName::gates(0, 1, 1),
            &SnapshotInput::Tree {
                tree: oid(&judged_tree),
                parent: oid(&other_commit),
            },
        )
        .expect("the judged tree is a tree of this repository");

    // The fixture pins `core.autocrlf=false` and `core.eol=lf`, so what a role
    // process reads back is the blob and not the platform's line endings.
    assert_eq!(
        fs::read_to_string(snapshot.path().join("replaced.txt")).expect("the checkout"),
        "A\n",
        "the manager's own commands already materialise the judged tree"
    );

    let runner = HostRunner::new().with_environment(base_without_replacement_isolation());
    let shown = gate_in(&runner, snapshot.path(), &["show", "HEAD:replaced.txt"]);
    assert_eq!(
        shown.stdout, "A\n",
        "a gate reading the snapshot through Git read the object `git replace` \
         points at, not the tree the snapshot was taken of"
    );
    let status = gate_in(&runner, snapshot.path(), &["status", "--porcelain"]);
    assert_eq!(
        status.stdout.trim(),
        "",
        "a gate saw the untouched snapshot as dirty, because Git compared its \
         index against the replacing tree"
    );

    fixture
        .manager
        .remove_snapshot(&mut NoHooks, &snapshot)
        .expect("Snapshot.Remove + Snapshot.RemoveIntent");
}

/// Where [`the_neutraliser_defeats_every_ambient_control_it_enumerates`] tells
/// its probe to do the work, and which of the two questions to answer;
/// `#[ignore]`-guarded for the reason [`REPLACEMENT_WITNESS`] is.
///
/// `pinned` is the neutralised leg: the names and then the measurement. `live`
/// is the controlled leg, and it asks **only** the measurement -- a controlled
/// leg that also checked the pinned names would fail for want of the pins
/// whatever the hostile value did, which would make it no evidence that the row
/// is a control at all, and so no evidence that the neutralised leg above it
/// means anything.
const REPLACEMENT_CONTROL_PROBE: &str = "UPSTROKE_PR271_REPLACEMENT_CONTROL_PROBE";

/// Whether a row of [`hostile_replacement_environments`] has to be a control on
/// every Git this suite runs on, or only on the ones that have it.
///
/// [`Reach::SomeGits`] is not a loophole: the row's neutralised leg is asserted
/// either way, and a row that is inert on this Git cannot be a masking vector
/// on this Git. What it admits is that Git changed. The one row that needs it
/// is the uncounted indexed configuration pair, and the reason is now measured
/// rather than assumed -- see that row.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Reach {
    EveryGit,
    SomeGits,
}

/// Which of a row's three legs to run.
///
/// The two that matter are [`Leg::Controlled`] and [`Leg::Treated`], and they
/// differ **only** by the row's treatment: both start from the neutralised
/// environment, both lift exactly the pins that would mask the row, and the
/// first must be replacement-live. That is what makes the second's failure
/// attributable to the row (PR #271, round 4). Until now the treated leg took
/// this process's environment raw, so `GIT_CONFIG_NOSYSTEM=1` exported into the
/// suite made the `GIT_CONFIG_SYSTEM` row inert and the grid exited `101`
/// blaming the row; and in the masking direction, an inert treatment
/// substituted for a real one exited `101` cleanly but **`0`** under an
/// exported `GIT_NO_REPLACE_OBJECTS=1`, because the grid credited the
/// environment's own suppression to the row.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Leg {
    /// Neutralised, the row's masking pins lifted, the row's controlled values
    /// applied, and **no treatment**. Must be replacement-live.
    Controlled,
    /// [`Leg::Controlled`] plus the row's treatment. This is where the row is
    /// measured to be a control at all.
    Treated,
    /// The row's controlled values and treatment applied as an operator's
    /// environment would have them, and *then* the neutralisation. Must be
    /// replacement-live: this is the claim the whole grid exists for.
    Neutralised,
}

/// One hostile environment per mechanism the enumeration claims to close,
/// built over `root`.
///
/// Every row is a way an operator, a wrapper or a machine can decide Git's
/// replacement behaviour for a child, measured one at a time on git 2.43.0.
/// The last row sets all of them at once, because a neutraliser that closes
/// each in isolation and leaves one open in combination is the shape this
/// pull request has already shipped twice.
struct HostileEnvironment {
    name: &'static str,
    reach: Reach,
    /// Pins [`without_ambient_replacement_controls`] installs that would mask
    /// this row, lifted from the controlled and treated legs alike so the row
    /// can act at all -- and never from the neutralised leg, which is the one
    /// asserting those pins win.
    ///
    /// Measured, git 2.43.0: `GIT_CONFIG_SYSTEM` is ignored outright while
    /// `GIT_CONFIG_NOSYSTEM` is set, and `HOME`/`XDG_CONFIG_HOME` are not read
    /// at all while `GIT_CONFIG_GLOBAL` is. A row whose pin is not lifted is
    /// not a weaker row, it is no row.
    lifted: &'static [&'static str],
    /// What puts the *dimension* this row acts in into a known,
    /// replacement-live state once its pins are lifted. Applied to the
    /// controlled leg and to the treated leg.
    controlled: Vec<(String, OsString)>,
    /// What makes the row hostile: the only difference between the controlled
    /// leg and the treated one.
    treatment: Vec<(String, OsString)>,
}

fn hostile_replacement_environments(root: &Path) -> Vec<HostileEnvironment> {
    let disables = root.join("disables.cfg");
    write_file(&disables, b"[core]\n\tuseReplaceRefs = false\n");
    // Written by Git's own configuration writer rather than by `format!`
    // (PR #271, round 4). A path is not a config value: measured on git
    // 2.43.0, an unquoted `.display()` of a directory containing `#` is
    // truncated at the comment character and the row silently stops being a
    // control, and one containing a backslash is read as an escape -- `git
    // config --list` over it exits `128`, `bad config line 2`. `git config
    // --file` quotes the first and doubles the second, and both then resolve.
    let including = root.join("including.cfg");
    write_include_path(&including, &disables);
    let home = root.join("home");
    write_file(
        &home.join(".gitconfig"),
        b"[core]\n\tuseReplaceRefs = false\n",
    );
    let xdg = root.join("xdg");
    write_file(
        &xdg.join("git").join("config"),
        b"[core]\n\tuseReplaceRefs = false\n",
    );
    let empty_home = root.join("empty-home");
    create_dir(&empty_home);
    let empty_xdg = root.join("empty-xdg");
    create_dir(&empty_xdg);
    // A template directory is the seventeenth mechanism, and it acts at
    // repository *creation*: `git init` copies this `config` into the new
    // repository's own, above everything `git init` writes there (measured,
    // git 2.43.0). Nothing an environment does afterwards can undo it, which
    // is why the probe's own `git init` runs in the environment under test.
    let template = root.join("template");
    write_file(
        &template.join("config"),
        b"[core]\n\tuseReplaceRefs = false\n",
    );

    let set = |key: &str, value: &OsStr| (key.to_owned(), value.to_owned());
    let row = |name: &'static str,
               reach: Reach,
               lifted: &'static [&'static str],
               controlled: Vec<(String, OsString)>,
               treatment: Vec<(String, OsString)>| HostileEnvironment {
        name,
        reach,
        lifted,
        controlled,
        treatment,
    };
    // Both file-backed rows below read a `HOME`/`XDG_CONFIG_HOME` pair, and
    // both legs of each get the same pair: only the one variable under test
    // differs between them.
    let neutral_dirs = || {
        vec![
            set("HOME", empty_home.as_os_str()),
            set("XDG_CONFIG_HOME", empty_xdg.as_os_str()),
        ]
    };
    let rows: Vec<HostileEnvironment> = vec![
        row(
            "GIT_NO_REPLACE_OBJECTS",
            Reach::EveryGit,
            &[],
            Vec::new(),
            vec![set("GIT_NO_REPLACE_OBJECTS", OsStr::new("1"))],
        ),
        row(
            "an indexed config pair, counted",
            Reach::EveryGit,
            &[],
            Vec::new(),
            vec![
                set("GIT_CONFIG_COUNT", OsStr::new("1")),
                set("GIT_CONFIG_KEY_0", OsStr::new("core.useReplaceRefs")),
                set("GIT_CONFIG_VALUE_0", OsStr::new("false")),
            ],
        ),
        // `Reach::SomeGits`, and the measurement behind it is corrected here
        // (PR #271, round 4). The claim this row used to carry -- that a lone
        // `GIT_CONFIG_KEY_0` takes effect on git 2.43.0 with no count -- was an
        // artefact of the environment it was measured in: this box's build
        // wrapper exports `GIT_CONFIG_COUNT=1` with an indexed pair of its own
        // into every `cargo test`, so the "uncounted" pair was counted. With
        // the count genuinely lifted, `git config --get core.useReplaceRefs`
        // exits `1` and prints nothing on git 2.43.0, and exits `0` printing
        // `false` with the count at `1`. The row is inert on this Git, kept as
        // `SomeGits` because the pair is real wherever a count reaches it and
        // the neutralised leg is asserted either way.
        row(
            "an indexed config pair, uncounted",
            Reach::SomeGits,
            &["GIT_CONFIG_COUNT"],
            Vec::new(),
            vec![
                set("GIT_CONFIG_KEY_0", OsStr::new("core.useReplaceRefs")),
                set("GIT_CONFIG_VALUE_0", OsStr::new("false")),
            ],
        ),
        row(
            "GIT_CONFIG_PARAMETERS",
            Reach::EveryGit,
            &[],
            Vec::new(),
            vec![set(
                "GIT_CONFIG_PARAMETERS",
                OsStr::new("'core.usereplacerefs'='false'"),
            )],
        ),
        row(
            "GIT_CONFIG_GLOBAL",
            Reach::EveryGit,
            &[],
            Vec::new(),
            vec![set("GIT_CONFIG_GLOBAL", disables.as_os_str())],
        ),
        row(
            "GIT_CONFIG_SYSTEM",
            Reach::EveryGit,
            &["GIT_CONFIG_NOSYSTEM"],
            Vec::new(),
            vec![set("GIT_CONFIG_SYSTEM", disables.as_os_str())],
        ),
        row(
            "GIT_CONFIG_GLOBAL through include.path",
            Reach::EveryGit,
            &[],
            Vec::new(),
            vec![set("GIT_CONFIG_GLOBAL", including.as_os_str())],
        ),
        row(
            "HOME",
            Reach::EveryGit,
            &["GIT_CONFIG_GLOBAL"],
            neutral_dirs(),
            vec![set("HOME", home.as_os_str())],
        ),
        row(
            "XDG_CONFIG_HOME",
            Reach::EveryGit,
            &["GIT_CONFIG_GLOBAL"],
            neutral_dirs(),
            vec![set("XDG_CONFIG_HOME", xdg.as_os_str())],
        ),
        row(
            "GIT_REPLACE_REF_BASE",
            Reach::EveryGit,
            &[],
            Vec::new(),
            vec![set("GIT_REPLACE_REF_BASE", OsStr::new("refs/elsewhere/"))],
        ),
        row(
            "GIT_TEMPLATE_DIR",
            Reach::EveryGit,
            &[],
            Vec::new(),
            vec![set("GIT_TEMPLATE_DIR", template.as_os_str())],
        ),
    ];
    let mut everything: Vec<(String, OsString)> = rows
        .iter()
        .flat_map(|row| row.treatment.iter().cloned())
        .collect();
    // `GIT_CONFIG` is enumerated and neutralised but is not a row of its own,
    // because it is not a control over what a Git child *reads*: measured, a
    // probe under it still honours `refs/replace/*`, and git-config(1) says the
    // variable has no effect on commands other than `git config`. What it
    // captures is a fixture's own `git config` **write**, which
    // `a_redirected_git_config_cannot_capture_a_fixtures_own_pin` measures
    // directly. It rides in the combination so the neutralised leg still has to
    // survive it beside everything else.
    everything.push(set("GIT_CONFIG", disables.as_os_str()));
    let mut rows = rows;
    rows.push(row(
        "all of them at once",
        Reach::EveryGit,
        // Every pin any row lifts, because the combination is every row.
        &[
            "GIT_CONFIG_COUNT",
            "GIT_CONFIG_NOSYSTEM",
            "GIT_CONFIG_GLOBAL",
        ],
        neutral_dirs(),
        everything,
    ));
    rows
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

/// A probe leg's exit status, said in a sentence a CI log's reader can use.
fn probe_outcome(status: std::process::ExitStatus) -> String {
    match status.code() {
        Some(0) => "replacements live".to_owned(),
        Some(code) if code == REPLACEMENT_DISABLED_EXIT => {
            "a Git child did not honour `refs/replace/*`".to_owned()
        }
        Some(code) => format!("the probe itself failed, exit {code}"),
        None => format!("the probe was killed by a signal ({status:?})"),
    }
}

/// Every name in the enumeration earns its place, and the measurement catches
/// what no name list reaches (PR #271, rounds 3 and 4).
///
/// The neutralisation is only *exercised* when the control it removes is
/// actually set, and CI sets none of them -- so without this grid a name could
/// be dropped from [`without_ambient_replacement_controls`] and nothing would
/// go red until a reviewer exported it, which is exactly how rounds 1 and 2
/// were found.
///
/// **Each row is run three times, and the first run is why the other two mean
/// anything** (round 4). [`Leg::Controlled`] establishes that the row's own
/// dimension is replacement-live before the treatment goes in;
/// [`Leg::Treated`] adds the treatment and nothing else, so a failure there is
/// the row's; [`Leg::Neutralised`] sets the hostile values as an operator would
/// and requires the neutralisation to win. A treated leg that ends in anything
/// but `0` or [`REPLACEMENT_DISABLED_EXIT`] is a **setup failure** and is
/// reported as one rather than counted as suppression -- a malformed
/// configuration file makes `git` exit `128`, and a grid that reads that as
/// evidence is a grid that passes for the wrong reason.
///
/// Every row is reported rather than the first failing one, because a grid that
/// stops at row 3 tells a CI run's reader nothing about rows 4 to 12.
///
/// `HOME`, `XDG_CONFIG_HOME` and `GIT_TEMPLATE_DIR` are in the grid and in
/// **neither** name list: the first two are closed by pinning
/// `GIT_CONFIG_GLOBAL`, the third by a name of its own in
/// `REPLACEMENT_CONTROLS_REMOVED`, and their treated legs fail in the
/// measurement rather than in the name check. That is the half of the closure
/// that does not depend on the enumeration being complete, and this is where it
/// is witnessed doing the work.
#[test]
fn the_neutraliser_defeats_every_ambient_control_it_enumerates() {
    let tree = scratch("replacement-controls");
    let root = tree.path();
    let rows = hostile_replacement_environments(root);
    assert_eq!(
        rows.len(),
        12,
        "one row per mechanism, plus the combination"
    );

    let mut wrong: Vec<String> = Vec::new();
    let mut inert: Vec<&str> = Vec::new();
    for row in &rows {
        let name = row.name;
        let controlled = run_replacement_control_probe(row, Leg::Controlled);
        let attributable = controlled.code() == Some(0);
        if !attributable {
            wrong.push(format!(
                "`{name}`: the controlled baseline for this row is not \
                 replacement-live -- {} -- so nothing the treatment does below \
                 is attributable to the treatment",
                probe_outcome(controlled)
            ));
        }

        let treated = run_replacement_control_probe(row, Leg::Treated);
        match treated.code() {
            Some(0) => {
                if row.reach == Reach::EveryGit && attributable {
                    wrong.push(format!(
                        "`{name}` is not a control at all on this Git: the probe \
                         passed with it set over a controlled baseline, so the \
                         neutralised leg above it proves nothing"
                    ));
                }
                inert.push(name);
            }
            Some(code) if code == REPLACEMENT_DISABLED_EXIT => {}
            _ => wrong.push(format!(
                "`{name}`: the treated leg neither observed a live read nor a \
                 suppressed one -- {} -- and a setup that never ran is not \
                 evidence that this row suppresses anything",
                probe_outcome(treated)
            )),
        }

        let neutralised = run_replacement_control_probe(row, Leg::Neutralised);
        if !neutralised.success() {
            wrong.push(format!(
                "`{name}` survived the neutralisation: {}",
                probe_outcome(neutralised)
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "the enumeration does not hold on this Git: {wrong:#?}"
    );
    assert!(
        inert.len() < rows.len(),
        "no row is a control on the Git running this suite, so this grid \
         measured nothing at all"
    );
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

/// Spawned by [`the_neutraliser_defeats_every_ambient_control_it_enumerates`].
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
    let slot = fixture.add_task(&mut NoHooks, "q", 1);
    let path = fixture
        .manager
        .slot_target(&slot)
        .expect("the worktree path");

    let held = git(&path, &["rev-parse", "HEAD^{tree}"]);
    let other = git(
        &fixture.base,
        &["rev-parse", &format!("{}^{{tree}}", fixture.seed)],
    );
    assert_ne!(held, other, "two distinct trees");

    assert!(
        matches!(
            fixture
                .manager
                .verify_worktree(&mut NoHooks, &slot, &Quiescence::HoldsTree(held.clone()))
                .expect("verify"),
            Ok(())
        ),
        "the worktree holds its own tree before anything is installed"
    );

    git(&fixture.base, &["replace", &held, &other]);
    assert_eq!(
        git(&fixture.base, &["replace", "-l"]),
        held,
        "the replacement is in place"
    );

    let verdict = fixture
        .manager
        .verify_worktree(&mut NoHooks, &slot, &Quiescence::HoldsTree(held.clone()))
        .expect("verify");
    assert!(
        matches!(verdict, Ok(())),
        "a worktree nothing wrote to is quiescent; Git answered about \
         `refs/replace/{held}` instead: {verdict:?}"
    );
}

// -----------------------------------------------------------------------
// Worktree.Verify and forced removal
// -----------------------------------------------------------------------

/// Every loose object in `objects/??/`, sorted.
///
/// Loose rather than `fsck`-reachable on purpose: a tree `write-tree`
/// creates is referenced by nothing, so a reachability oracle would not see
/// it, and the thing `identity` forbids is the *write*, not the reference.
fn loose_objects(common_git_dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let objects = common_git_dir.join("objects");
    let Ok(fanout) = fs::read_dir(&objects) else {
        return found;
    };
    for entry in fanout.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.len() != 2 || !name.chars().all(|c| c.is_ascii_hexdigit()) {
            continue;
        }
        if let Ok(inner) = fs::read_dir(entry.path()) {
            for object in inner.flatten() {
                found.push(format!("{name}{}", object.file_name().to_string_lossy()));
            }
        }
    }
    found.sort();
    found
}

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

/// One `-z --name-status` record: a status field and its path fields.
fn status_record(status: &[u8], paths: &[&[u8]]) -> Vec<u8> {
    let mut bytes = status.to_vec();
    bytes.push(0);
    for path in paths {
        bytes.extend_from_slice(path);
        bytes.push(0);
    }
    bytes
}

/// A well-formed SHA-1 object id of an object no fixture has: it passes every
/// argument check and then makes the Git child itself fail, which is the only
/// way into a funnel body's failure path.
const ABSENT_COMMIT: &str = "0000000000000000000000000000000000000001";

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

    // The child died at `IdUnread`: the object is in the store and no id
    // was ever recorded anywhere.
    let unreachable = unreachable_objects(&repository).expect("fsck");
    assert!(
        !unreachable.is_empty(),
        "the object the child wrote survives its death"
    );
    assert_eq!(
        classify_object_residue(
            EffectSiteId::Object(ObjectSite::CandidateCommitTree),
            &ResidueTarget::new(&repository)
        )
        .expect("classify"),
        ObjectResidue::Internal,
        "and the durable state classifies as the internal residue class"
    );
    assert!(!tree.is_empty());
    let _ = fs::remove_dir_all(repository.parent().unwrap_or(&repository));
}

/// Where the helper tells its parent which repository to inspect.
const ID_UNREAD_RECORD: &str = "UPSTROKE_PR5A_ID_UNREAD_RECORD";

/// Set to make [`abort_probe_helper`] abort.
///
/// Guarded by a variable for the same reason [`id_unread_kill_helper`] is: the
/// item is `#[ignore]`, but a run with `--include-ignored` would otherwise
/// abort the whole test process.
const ABORT_PROBE: &str = "UPSTROKE_PR136_ABORT_PROBE";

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

/// Set to make [`exit_one_probe_helper`] exit 1.
const EXIT_ONE_PROBE: &str = "UPSTROKE_PR136_EXIT_ONE_PROBE";

/// Exit 1, which is what the mutation pass 2 named turns an abort into.
#[test]
#[ignore = "subprocess helper"]
fn exit_one_probe_helper() {
    if std::env::var_os(EXIT_ONE_PROBE).is_none() {
        return;
    }
    std::process::exit(1);
}

/// Set to make [`exit_134_probe_helper`] exit 134.
const EXIT_134_PROBE: &str = "UPSTROKE_PR292_EXIT_134_PROBE";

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

/// How long [`the_abort_oracle_separates_an_abort_from_an_exit_of_one`] waits
/// for each probe. A probe ends at once when it ends as its name says, so the
/// bound bounds a probe that does not, never a healthy one.
const PROBE_BOUND: std::time::Duration = std::time::Duration::from_secs(120);

/// Launch the probe `helper` with `switch` set, and return how it ended.
///
/// Through `run_kill_child_within`, so a probe still running at
/// [`PROBE_BOUND`] is killed and reaped there, and this fails naming it rather
/// than waiting on it (#292's review round 6: the oracle's test waited on its
/// probes without a deadline).
fn probe_end(helper: &str, switch: &str) -> std::process::ExitStatus {
    run_kill_child_within(helper, &[(switch, std::ffi::OsStr::new("1"))], PROBE_BOUND)
        .unwrap_or_else(|| {
            panic!(
                "the probe `{helper}` did not end within {PROBE_BOUND:?}, and was killed and reaped"
            )
        })
}

/// The abort oracle is tested, on every platform, against the ends it must
/// not accept (PR #136 pass 2, finding 2; #292's review round 5, finding 1).
///
/// The finding was Windows-shaped: there `died_by_abort` was a *negation* —
/// unsuccessful, and not the panic's 101. A negation admits
/// `process::exit(1)`, so changing only the Windows arm of `Injection::Kill`
/// from `abort()` to `exit(1)` left `a_kill_at_id_unread_aborts_before_the_id_is_recorded`
/// green there, and #292's kill witnesses passed over children that exited
/// 134 instead of aborting. **The Unix legs cannot see that mutation** —
/// measured: with `Injection::Kill` changed to `exit(1)`, that test fails on
/// Linux at the reviewed head as well, because the Unix arm names `SIGABRT` —
/// so Linux was never going to witness the repair through that test.
///
/// This one witnesses it everywhere, by testing the oracle rather than the
/// funnel: real children, one aborting, one exiting 1 and one exiting 134, and
/// the predicates applied to each. The negation the Windows arm was accepts
/// all three; `died_by_abort`, whose Windows arm now names the status an abort
/// exits with, and a comparison against a *measured* abort accept only the
/// abort. The abort is real, so a Windows whose abort ended with another
/// status fails the first premise. Each probe is launched with a deadline
/// ([`probe_end`]): one that does not end fails the test at [`PROBE_BOUND`],
/// killed and reaped, instead of holding it.
#[test]
fn the_abort_oracle_separates_an_abort_from_an_exit_of_one() {
    let aborted = probe_end("workspace_manager::tests::abort_probe_helper", ABORT_PROBE);
    let exited = probe_end(
        "workspace_manager::tests::exit_one_probe_helper",
        EXIT_ONE_PROBE,
    );
    let exited_134 = probe_end(
        "workspace_manager::tests::exit_134_probe_helper",
        EXIT_134_PROBE,
    );

    // The premises: each child really ended the way its name says.
    assert!(
        died_by_abort(&aborted),
        "the abort probe must abort: {aborted:?}"
    );
    assert_eq!(
        exited.code(),
        Some(1),
        "the exit probe must exit 1: {exited:?}"
    );
    assert_eq!(
        exited_134.code(),
        Some(134),
        "the second exit probe must exit 134: {exited_134:?}"
    );

    // What `died_by_abort` was on Windows until #292, written out and applied
    // here so the weakness stays demonstrated rather than described:
    // unsuccessful, and not the panic's 101. It accepts EVERY child.
    let windows_form = |status: &std::process::ExitStatus| {
        const PANIC: i32 = 101;
        !status.success() && status.code() != Some(PANIC)
    };
    assert!(
        windows_form(&aborted) && windows_form(&exited) && windows_form(&exited_134),
        "the negation accepts every end, which is the finding: {aborted:?} vs {exited:?} vs \
         {exited_134:?}"
    );

    // And the oracle does not, on any platform.
    assert!(
        !died_by_abort(&exited) && !died_by_abort(&exited_134),
        "`died_by_abort` must reject an exit of 1 and an exit of 134 on every platform: \
         {exited:?}, {exited_134:?}"
    );

    // Nor does a comparison against the measured abort.
    assert!(
        !same_end(&aborted, &exited),
        "an abort and an exit of 1 must not be the same end on any platform: {aborted:?} \
         vs {exited:?}"
    );
    assert!(
        same_end(&aborted, &aborted),
        "…while an abort is the same end as itself, or the comparison rejects everything"
    );
}

/// Whether two exit statuses are the **same end**, by value.
///
/// Not "both unsuccessful": that is the negation `died_by_abort` fell back on
/// for Windows until #292, and it accepts every failing exit there is. On Unix
/// an end is a signal or a code; on Windows it is a code. Two ends are the same
/// when those agree.
fn same_end(left: &std::process::ExitStatus, right: &std::process::ExitStatus) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt as _;
        left.signal() == right.signal() && left.code() == right.code()
    }
    #[cfg(not(unix))]
    {
        left.code() == right.code()
    }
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

fn classify(site: EffectSiteId, target: &ResidueTarget<'_>) -> ObjectResidue {
    classify_object_residue(site, target).expect("the classifier answers")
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

/// [`SampledChild::command`] runs the program it is given, on every
/// platform: a spawn that went back to `Command::new("git")` fails here.
#[test]
fn sampled_git_child_runs_the_program_it_is_given() {
    let program = Path::new("sampler-probe-real-git");
    let command = SampledChild::command(program, Path::new("."), &["status".to_string()]);
    assert_eq!(command.get_program(), program.as_os_str());
}

/// The MSYS2 environment directories Git for Windows installs its real git
/// under, any of which can be the `<prefix>` of `git --exec-path`.
const MINGW_PREFIXES: [&str; 4] = ["mingw64", "ucrt64", "clangarm64", "mingw32"];

/// Whether `program` is Git for Windows' real git, `<MinGW prefix>\bin\git.exe`,
/// rather than a launcher. It splits on both `\` and `/` itself, not through
/// [`Path`]'s separator, so a Windows path reads the same on every platform and
/// the mixed separators `git --exec-path` leads to are accepted.
///
/// It decides on the path's encoded bytes, not on a lossy string:
/// `standards/08_standards_filesystems_persistence_paths.md` allows those for
/// diagnostics only, and this is an identity decision. Both separators are
/// ASCII, and an ASCII byte in an encoded `OsStr` is always that character, so
/// splitting the bytes at them splits the path. `git.exe` and `bin` must match
/// exactly; the prefix matches without regard to ASCII case.
fn is_mingw_real_git(program: &Path) -> bool {
    let mut components = program
        .as_os_str()
        .as_encoded_bytes()
        .rsplit(|&byte| byte == b'\\' || byte == b'/')
        .filter(|part| !part.is_empty());
    components.next() == Some(b"git.exe".as_slice())
        && components.next() == Some(b"bin".as_slice())
        && components.next().is_some_and(|prefix| {
            MINGW_PREFIXES
                .iter()
                .any(|mingw| prefix.eq_ignore_ascii_case(mingw.as_bytes()))
        })
}

/// Whether the census sampler may run `program` as its git, on a Windows host
/// when `windows` is set: there only Git for Windows' real git
/// ([`is_mingw_real_git`]) may be sampled, because killing a launcher leaves the
/// real git running (`PR249-KILL-SAMPLER-WINDOWS-WRAPPER`). Elsewhere any
/// program may. [`SampledChild::program`] asserts this with `cfg!(windows)`;
/// taking the host as an argument lets a test ask about a Windows host on every
/// platform.
fn may_sample_as_git(program: &Path, windows: bool) -> bool {
    !windows || is_mingw_real_git(program)
}

/// [`SampledChild::spawn`] runs [`SampledChild::program`], on every platform:
/// the child records the program its own `Command` spawned, and that is the
/// program `program()` answers. On Windows it must also be the real git.
///
/// What this cannot show is stated here. Off Windows, `program()` is `git` by
/// name. A spawn that ran `git` by name instead would look the same there, so
/// only a Windows run can catch that edit. Where git resolves, nothing shows
/// that `program()` consults the decision. Where it does not resolve, both
/// Windows-side tests fail on the same predicate: this one and
/// `sampled_git_child_runs_the_resolved_real_git_on_windows`. A real git
/// outside the four MinGW prefixes is refused.
#[test]
fn sampled_git_child_spawn_runs_the_sampled_program() {
    let tree = scratch("sampled-git-spawn");
    let mut child = SampledChild::spawn(tree.path(), &["--version".to_string()]);
    let status = child.wait().expect("reap the sampled git child");
    assert!(
        status.success(),
        "{:?} --version ended {status:?}",
        child.spawned_program
    );
    assert_eq!(child.spawned_program, SampledChild::program());
    if cfg!(windows) {
        assert!(
            is_mingw_real_git(&child.spawned_program),
            "the census sampler spawned {:?}, not the real git",
            child.spawned_program
        );
    }
}

/// [`SampledChild::program`] is [`super::fixture::sampled_git`]'s: on
/// Windows the real `<MinGW prefix>\bin\git.exe` (`mingw64`, or `ucrt64` on
/// newer images), and `git` by name elsewhere.
#[test]
fn sampled_git_child_runs_the_resolved_real_git_on_windows() {
    let program = SampledChild::program();
    assert_eq!(program, super::fixture::sampled_git());
    if cfg!(windows) {
        // The MinGW prefix varies by Git for Windows build (CI's hosted image used `ucrt64`);
        // `cmd\git.exe` and the Git root's `bin\git.exe` are launchers and fail this check.
        assert!(
            is_mingw_real_git(program),
            "the census sampler runs {program:?}, not the real git"
        );
    } else {
        assert_eq!(program, Path::new("git"));
    }
}

/// A sampled git's own children die with its kill, on every platform: git
/// runs an alias whose shell writes `started`, then waits on its stdin, then
/// writes `late`; once `started` exists the child is killed, its stdin is
/// then closed, and after the wait `late` does not exist. On Unix the
/// process-group kill passes it and a kill of the direct child alone
/// (`Child::kill`) fails it, because the surviving shell reads end-of-file
/// and writes `late` before the group empties, and the wait awaits that; on
/// Windows it is what shows the job's kill reaches what git started.
///
/// The alias holds no quote of its own: bare words, `;` and `>` mean the
/// same to Git for Windows' `sh` and to a Unix `sh`, and an argument with no
/// quote in it passes through Windows' command line back to git unchanged.
#[test]
fn a_sampled_childs_own_children_die_with_its_kill() {
    let tree = scratch("sampled-git-own-children");
    let repository = tree.path();
    git(repository, &["init", "-q"]);
    let started = repository.join("started");
    let late = repository.join("late");
    let mut command = SampledChild::command(
        SampledChild::program(),
        repository,
        &[
            "-c".to_owned(),
            "alias.hold=!echo started > started; read hold; echo late > late".to_owned(),
            "hold".to_owned(),
        ],
    );
    command.stdin(Stdio::piped());
    let mut child = SampledChild::spawn_command(command);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let mut seen = started.exists();
    while !seen && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
        seen = started.exists();
    }
    // Killed and reaped whether or not the shell got going, so a failure
    // below leaves nothing running. Its stdin is closed between the two: a
    // shell the kill missed reads end-of-file there and writes `late`, and
    // the wait does not end until every process git started is gone.
    let killed = child.kill();
    drop(child.child.stdin.take());
    let status = child.wait().expect("reap the sampled git child");
    assert!(
        seen,
        "the alias's shell never wrote {} within 60 s; git ended {status:?}",
        started.display()
    );
    assert!(
        !late.exists(),
        "{} exists: a process the sampled git started outlived its kill (the kill answered \
         {killed:?})",
        late.display()
    );
    assert_eq!(
        launch_end(&status),
        LaunchEnd::Killed,
        "the sampled git ended {status:?}, not by the kill (the kill answered {killed:?})"
    );
}

/// One site's sampling run: the packet's record, and the per-sample
/// observations it was tallied from.
///
/// The two are carried separately because the record alone cannot be
/// checked (`PR5-CONF-004`). `histogram.internal += 1` → `histogram.none +=
/// 1` survived the whole suite: which bucket a sample lands in is a race, so
/// no assertion on the *counts* can catch a swapped arm, and the only
/// available oracle is the classifier's own answers, tallied a second time
/// by something that is not the code under test.
struct SamplingRun {
    record: SamplingRecord,
    /// The timescale the kill ladder was cut from, and whether it was measured
    /// on this machine or replayed from `UPSTROKE_RESIDUE_BUDGET_US`. This is the
    /// only variance a replay can pin -- see [`measure_budget`] -- so it is the
    /// most a recorded run can offer. It is not *all* the variance: actual
    /// firing times, Git's progress, cache state and scheduling still differ, so
    /// a replay reproduces the nominal ladder rather than the original run.
    budget: std::time::Duration,
    replayed: bool,
    /// What `classify_object_residue` answered for each sample, in order.
    /// `None` is a sample it could not classify at all.
    observed: Vec<Option<ObjectResidue>>,
    /// What the classifier said when it *refused* a sample, one line each.
    ///
    /// A refusal and an unclassifiable residue both arrive in `observed` as
    /// `None`, and the assertion they fail is worded for the second of them.
    /// The words that tell the two apart are here, so a red run says which it
    /// met instead of naming only the one it probably did not. Each is
    /// followed by that sample's [`report_sample`].
    refusals: Vec<String>,
    /// The [`report_sample`] of each sample whose recovery ran and left its
    /// slot or registration behind (`record.recovered` false), taken before
    /// the recovery ran, one entry each.
    unrecovered: Vec<String>,
}

/// Tally per-sample observations into the packet's histogram.
///
/// The single place the mapping from class to bucket is written, so the test
/// can check it against an independent tally of the same list.
fn tally(observed: &[Option<ObjectResidue>]) -> (ClassHistogram, u32) {
    let mut histogram = ClassHistogram::default();
    let mut unclassified = 0;
    for sample in observed {
        match sample {
            Some(ObjectResidue::None) => histogram.none += 1,
            Some(ObjectResidue::Internal) => histogram.internal += 1,
            Some(ObjectResidue::After) => histogram.after += 1,
            None => unclassified += 1,
        }
    }
    (histogram, unclassified)
}

/// No sampled funnel builds a Git argument from a literal (Fable's
/// `PR5-CONF-004`).
///
/// Sharing the lists makes the *transcription* impossible.
/// `command_internal_sub_effects` (ii) says the sampled child is "the Git
/// child of the site", and a child spawned with a different argv is a
/// different child however faithful the list is. The two axes are the *shared
/// list* and the *call site that uses it*: sharing covers the first, and only
/// reading the call sites can see the second.
///
/// # This is a tripwire, not a guarantee, and it says so
///
/// **Every claim this census used to make has been withdrawn**, over three
/// frontier passes that each walked around it a different way (PR #136,
/// findings `PR136-P3-SAMPLED-ARGV-CENSUS-IS-FAIL-OPEN`,
/// `PR136-PASS2-P1-CENSUS-EXTENT-FORGED-BY-A-LITERAL` and
/// `PR136-PASS3-P1-CENSUS-EXTENT-FORGED-BY-A-DECOY`). A census over source
/// text cannot hold a behaviour claim, and this one has now been shown not to
/// three times:
///
/// * a sibling spelling: `argv.push("--ignore-errors".into())` adds a fixed
///   Git argument and moves neither `OsString::from` count;
/// * a false boundary: a raw string holding a line of four spaces and a brace
///   ended the body early, so the declared counts were satisfied by what was
///   injected before the cut;
/// * a decoy: the scan takes the **first global** `.find` of the signature and
///   never proves the match is in `impl WorkspaceManager`, so an earlier
///   method of that name with an empty body on another type absorbs it while
///   the real one grows an argument.
///
/// The first two are closed — literals are counted, the extent comes from the
/// blanked text. **The third is not, and no third repair is being attempted**:
/// two passes produced two forgeries, and a third piece of machinery in the
/// same place is what this pull request stopped doing.
///
/// So what it asserts is exactly this and nothing more: **these four funnel
/// bodies contain no inline literal Git argument, and hold the declared number
/// of literals and `OsString::from` arguments, today.** It is a tripwire that
/// catches a careless edit. It does not establish that the sampled child runs
/// the funnel's argv, and **§12's domain-boundary requirement is unmet here**,
/// which the row records rather than this doc pretending otherwise. The
/// structural version — comparing what the funnel passes against what
/// `sampled_command` passes, as values at run time — needs a seam in the
/// parent's argv construction and is a deferred row.
#[test]
fn no_sampled_funnel_builds_its_argv_from_a_literal() {
    // (function, how many `OsString::from(<expression>)` arguments it adds
    // beyond its shared list, how many string literals its body holds at all,
    // and what those literals are).
    const SAMPLED: &[(&str, usize, usize, &str)] = &[
        (
            "pub fn add_worktree(",
            1,
            1,
            "the commit is the dynamic argument, the path is a PathBuf; the one literal is \
             the `operation: \"create\"` field of a Filesystem error, not a Git argument",
        ),
        (
            "pub fn candidate_stage(",
            2,
            0,
            "two dynamic arguments and no literal: `CANDIDATE_STAGE_MANIFEST_EXCLUSION` \
             completed by the manifest's spelling, appended to the shared list only when an \
             untracked, unignored regular file holds the manifest's name (`manifest_name`), \
             which the sampler's populated worktree never does, so its child runs the list \
             bare as the funnel does there; and `CANDIDATE_STAGE_MANIFEST_CLEAN_PATHSPEC` \
             completed the same way, the argument of the separate `clean` child that removes \
             the worker's manifest; the declared-resolution children it runs before the \
             sampled `add -A` take their argv from `DeclaredResolution::argv`, whose fixed \
             words are `RESOLUTION_ADD_ARGV` and `RESOLUTION_RM_ARGV`",
        ),
        (
            "pub fn candidate_write_tree(",
            0,
            1,
            "no dynamic argument; the one literal is the name closure 1's check before the \
             write gives the read in its refusal (`answered_whole`, the external-prune \
             follow-up), not a Git argument",
        ),
        (
            "pub fn proposal_cherry_pick(",
            1,
            2,
            "the commit to pick is the dynamic argument; the two literals are the argv of a \
             SECOND, unsampled Git child, `git rev-parse HEAD`, which this funnel runs after \
             the pick to read the proposal commit",
        ),
    ];
    // CRLF normalized first: the Windows legs check this tree out with it,
    // and `find("\n    }\n")` does not match `\r\n    }\r\n`. Measured — this
    // census passed on Linux and panicked "the function ends" on the guest.
    let source =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/workspace_manager.rs"))
            .expect("the funnel module's source")
            .replace("\r\n", "\n");
    for (signature, dynamic, literal, what) in SAMPLED {
        let counts = sampled_argv_counts(&source, signature);
        assert_eq!(
            counts.from_literal, 0,
            "`{signature}` builds {} Git argument(s) from a string literal; every fixed \
                 argument belongs in the shared list the kill sampler reads, or the sampler \
                 stops running the command the funnel runs",
            counts.from_literal
        );
        assert_eq!(
            counts.dynamic, *dynamic,
            "`{signature}` adds {} dynamic Git argument(s), not {dynamic} ({what}); if that \
                 is deliberate, `sampled_command` needs the same one",
            counts.dynamic
        );
        // The literal count, which is what the two above do not see (PR #136
        // pass 1, finding 3): `"--ignore-errors".into()` is a fixed Git
        // argument beside the shared list and moves neither of them. Every
        // literal a body holds is declared, so growing one — for an argument
        // or for anything else — is a number that stops matching rather than
        // a change nobody reads.
        assert_eq!(
            counts.literals, *literal,
            "`{signature}` holds {} string literal(s), not {literal} ({what}); a literal \
                 added here may be a Git argument the kill sampler does not run",
            counts.literals
        );
    }
}

/// How many `OsString::from("…")` and how many `OsString::from(…)` the body of
/// `signature` holds, in that order.
///
/// **Comments blanked, string literals kept.** The needle lives *inside* a
/// literal — `OsString::from("` ends in the literal's own opening quote — so
/// the sibling blanker, which blanks a literal including its quotes, would
/// search for bytes the haystack can no longer contain; `blank_comments`' own
/// documentation says exactly that, which is why there are two of them.
/// Blanking at all is §12 and `PR4-CENSUS-COMMENT-ORACLE`: a census that
/// counts a comment counts prose, and a funnel body is where a comment about
/// `OsString::from(` is most likely to be written.
///
/// Takes the source as text so
/// [`residue_and_locks::the_sampled_argv_census_counts_code_and_never_comments`] can drive it
/// against an injected violation.
fn sampled_argv_counts(source: &str, signature: &str) -> SampledArgvCounts {
    // **The extent is found structurally, the counting is not** (PR #136
    // pass 2, finding 1). The needles live inside string literals, so the
    // counting text must keep them — and a text that keeps its literals can
    // carry a *false function boundary*: a raw string holding a line of four
    // spaces and a brace ends the body early, and the census then reads a
    // truncated function while its declared numbers are satisfied by whatever
    // was injected before the cut. The reviewer's reproduction added a Git
    // argument and a boundary together and stayed green.
    //
    // So the boundary comes from `blank_comments_and_strings`, where no
    // literal survives to forge one, and the counting from `blank_comments`
    // over the same byte range. The first blanker replaces each blanked byte
    // with a space rather than deleting it, so one range indexes both texts —
    // that is the property this depends on, and it is that function's, tested
    // there.
    let structural = crate::effects::blank_comments_and_strings(source);
    let at = structural
        .find(signature)
        .unwrap_or_else(|| panic!("`{signature}` is no longer in this file"));
    let start = at + signature.len();
    let end = start
        + structural[start..]
            .find("\n    }\n")
            .expect("the function ends");
    let body = crate::effects::blank_comments(&source[start..end]);
    let bytes = body.as_bytes();
    let mut literals = 0_usize;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            literals += 1;
            i += 1;
            while i < bytes.len() && bytes[i] != b'"' {
                i += if bytes[i] == b'\\' { 2 } else { 1 };
            }
        }
        i += 1;
    }
    SampledArgvCounts {
        from_literal: body.matches("OsString::from(\"").count(),
        dynamic: body.matches("OsString::from(").count(),
        literals,
    }
}

/// What [`sampled_argv_counts`] found in one funnel body.
#[derive(Debug, PartialEq, Eq)]
struct SampledArgvCounts {
    /// `OsString::from("…")` — a fixed Git argument spelt inline.
    from_literal: usize,
    /// `OsString::from(…)` of any kind, fixed or dynamic.
    dynamic: usize,
    /// **Every** string literal in the body, whatever it is for.
    ///
    /// The two counts above match two exact spellings, and a census over
    /// source text is satisfied by any sibling spelling — PR #136 pass 1,
    /// finding 3, with the reproduction `"--ignore-errors".into()`, which adds
    /// a fixed Git argument beside the shared list while leaving both of them
    /// unchanged. This count is not fooled by that one, because the argument
    /// is still a literal. It is fooled by a `const`, a variable or a call,
    /// which is why the claim this census carries is narrowed to what it can
    /// actually support and the structural version is a deferred row.
    literals: usize,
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

fn sample_slot(site: EffectSiteId, fixture: &Fixture, run: u32) -> Slot {
    match site {
        EffectSiteId::Object(ObjectSite::ProposalCherryPick) => Slot::Staging {
            sequence: u64::from(run),
        },
        _ => fixture.task("alpha", run),
    }
}

/// The exact command the site's funnel runs, and where it runs it.
fn sampled_command(site: EffectSiteId, fixture: &Fixture, slot: &Slot) -> (Vec<String>, PathBuf) {
    let path = fixture.manager.slot_path(slot);
    // Read from the funnel's own lists rather than transcribed from them
    // (Fable's `PR5-CONF-004`): the transcription was faithful and nothing
    // kept it so, and a funnel that grew a flag would leave the sampler
    // sampling a stale command with every assertion here still green.
    let fixed = |argv: &[&str]| -> Vec<String> { argv.iter().map(|a| (*a).to_owned()).collect() };
    match site {
        EffectSiteId::Object(ObjectSite::CandidateStage) => {
            (fixed(&WorkspaceManager::CANDIDATE_STAGE_ARGV), path)
        }
        EffectSiteId::Object(ObjectSite::CandidateWriteTree) => {
            (fixed(&WorkspaceManager::CANDIDATE_WRITE_TREE_ARGV), path)
        }
        EffectSiteId::Object(ObjectSite::ProposalCherryPick) => {
            let mut argv = fixed(&WorkspaceManager::PROPOSAL_CHERRY_PICK_ARGV);
            argv.push(fixture.side.clone());
            (argv, path)
        }
        EffectSiteId::Worktree(WorktreeSite::Add) => {
            let mut argv = fixed(&WorkspaceManager::WORKTREE_ADD_ARGV);
            argv.push(path.to_string_lossy().into_owned());
            argv.push(fixture.head.clone());
            (argv, fixture.base.clone())
        }
        other => panic!("`{other}` is not one of the four commands the contract samples"),
    }
}

/// How long the same command takes when nothing kills it.
///
/// Measured in a **probe slot of its own**, which is then removed. The
/// first draft measured it in the very worktree the next sample would kill
/// in, and the probe therefore *performed* the command first: `write-tree`
/// found a valid cache-tree and every one of its eight samples classified
/// `None`, which read as a stable histogram and was an artefact of the
/// fixture. A probe that mutates the state under test is the
/// "environment assumption in a test" class this project has recorded.
fn measure_budget(site: EffectSiteId, fixture: &Fixture) -> std::time::Duration {
    let probe = match site {
        EffectSiteId::Object(ObjectSite::ProposalCherryPick) => Slot::Staging { sequence: 9_999 },
        _ => fixture.task("probe", 9_999),
    };
    fixture
        .manager
        .write_intent(&mut NoHooks, &probe)
        .expect("probe intent");
    let path = fixture.manager.slot_path(&probe);
    let elapsed = if site == EffectSiteId::Worktree(WorktreeSite::Add) {
        let (args, cwd) = sampled_command(site, fixture, &probe);
        let start = std::time::Instant::now();
        let output = git_out(&cwd, &args.iter().map(String::as_str).collect::<Vec<_>>());
        assert!(output.status.success(), "the probe must really run");
        start.elapsed()
    } else {
        fixture
            .manager
            .add_worktree(&mut NoHooks, &probe, &fixture.head)
            .expect("probe worktree");
        populate_for_sampling(site, &path);
        let (args, cwd) = sampled_command(site, fixture, &probe);
        let start = std::time::Instant::now();
        let output = git_out(&cwd, &args.iter().map(String::as_str).collect::<Vec<_>>());
        assert!(
            output.status.success(),
            "the probe must really run: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        start.elapsed()
    };
    fixture
        .manager
        .remove_worktree(&mut NoHooks, &probe)
        .expect("remove the probe");
    fixture
        .manager
        .remove_intent(&mut NoHooks, &probe)
        .expect("remove the probe intent");
    elapsed.max(std::time::Duration::from_micros(200))
}

/// A recorded timescale to replay instead of measuring one.
///
/// **There is no random number generator in this sampler and nothing to seed.**
/// The kill ladder is a fixed set of fractions — `(run + 1) / (SAMPLING_N + 1)` —
/// of a single duration, and that duration is how long one real `git` took on
/// this machine at this moment. Load, page cache and disk move it; the fractions
/// never move. So the measured budget is the only variance a replay can pin,
/// and pinning it is the nearest thing to a reproducible failure available here
/// -- the ladder becomes identical, though the firing times it produces and
/// Git's own progress against them still vary run to run.
///
/// A fixed default would be worse than the status quo: the point of re-measuring
/// on every run is that the ladder lands in different places on different
/// machines, which is how a sampler with `SAMPLING_N = 8` covers more than eight
/// kill points over its lifetime. The measurement stays; it is merely recorded,
/// and overridable when replaying one specific red run.
/// The sites this sampler drives, and therefore the only sites a replay spec
/// may name.
///
/// Shared with [`parse_budget_spec`] so the two cannot disagree. Validating
/// against the whole `EffectSiteId` registry was not enough: it accepted
/// `Object.CandidateCommitTree` — a real site nothing here samples — whereupon
/// every site fell through to a fresh measurement and the run reported success
/// having replayed nothing. That is the same fail-open the strictness was added
/// to remove, wearing a name that passes validation.
const SAMPLED_SITES: [EffectSiteId; 4] = [
    EffectSiteId::Object(ObjectSite::CandidateStage),
    EffectSiteId::Object(ObjectSite::CandidateWriteTree),
    EffectSiteId::Object(ObjectSite::ProposalCherryPick),
    EffectSiteId::Worktree(WorktreeSite::Add),
];

/// Why a `UPSTROKE_RESIDUE_BUDGET_US` spec was refused.
#[derive(Debug, PartialEq, Eq)]
enum BudgetSpecError {
    /// An entry with no `=`.
    Malformed(String),
    /// A site name no `EffectSiteId` answers to. Almost always a typo — and a
    /// typo is **indistinguishable from "leave this site to measure"** unless
    /// every entry is validated, which is why this is an error rather than a
    /// miss.
    UnknownSite(String),
    /// A real site that this sampler never drives. Distinct from
    /// [`Self::UnknownSite`] because the fix is different: the name is spelled
    /// correctly and simply cannot be replayed, which the message should say
    /// rather than claiming it does not exist.
    NotSampled(String),
    /// A value that is not a positive whole number of microseconds.
    NotAPositiveInteger(String),
    /// A value past [`MAX_REPLAY_BUDGET_US`].
    AboveCeiling { site: String, micros: u64 },
    /// The same site named twice, where which one wins would depend on order.
    Duplicate(String),
}

/// The largest replay budget a spec may ask for.
///
/// Four sites each wait out a ladder summing to about four budgets, so the
/// whole sampling costs roughly `16 x budget`. At five seconds that is 80
/// seconds of waiting — generous, since red runs recorded budgets of
/// 827.468 ms (`Object.CandidateStage`, hosted macOS, 2026-11-27, run
/// 46020861627, job 140579863888) and, at the same site, 785.585 ms
/// (2026-11-24, run 45479941648), and bounded, which unbounded input was
/// not: `u64::MAX` parsed happily and asked its first rung to sleep about
/// 64,949 years, ending only at CI's job timeout.
const MAX_REPLAY_BUDGET_US: u64 = 5_000_000;

/// Parse a replay spec, validating **every** entry, and return the budget for
/// `site` if the spec names it.
///
/// Takes the spec as an argument rather than reading the environment, so it can
/// be unit tested without mutating process-global state that parallel tests
/// share. [`replayed_budget`] does the environment read at the edge.
fn parse_budget_spec(
    raw: &str,
    site: EffectSiteId,
) -> Result<Option<std::time::Duration>, BudgetSpecError> {
    let mut found = None;
    let mut seen: Vec<String> = Vec::new();
    for entry in raw
        .split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
    {
        let (name, micros) = entry
            .split_once('=')
            .ok_or_else(|| BudgetSpecError::Malformed(entry.to_owned()))?;
        let (name, micros) = (name.trim(), micros.trim());
        // Validated against the real site registry, not a list of the four this
        // test samples, so a name that is merely misspelled is caught the same
        // way as one that does not exist at all.
        let named = EffectSiteId::from_name(name)
            .map_err(|_| BudgetSpecError::UnknownSite(name.to_owned()))?;
        if !SAMPLED_SITES.contains(&named) {
            return Err(BudgetSpecError::NotSampled(name.to_owned()));
        }
        if seen.iter().any(|already| already == name) {
            return Err(BudgetSpecError::Duplicate(name.to_owned()));
        }
        seen.push(name.to_owned());
        let value = micros
            .parse::<u64>()
            .ok()
            .filter(|value| *value > 0)
            .ok_or_else(|| BudgetSpecError::NotAPositiveInteger(entry.to_owned()))?;
        if value > MAX_REPLAY_BUDGET_US {
            return Err(BudgetSpecError::AboveCeiling {
                site: name.to_owned(),
                micros: value,
            });
        }
        if named == site {
            found = Some(std::time::Duration::from_micros(value));
        }
    }
    Ok(found)
}

/// Decide a replay from what the environment gave us.
///
/// Takes the [`std::env::var`] result rather than reading it, so the three
/// cases can be tested without mutating process-global state that parallel
/// tests share. The distinction matters: `var` reports **`NotPresent` and
/// `NotUnicode` as different errors**, and collapsing them made a spec that
/// was present but not valid UTF-8 look exactly like no spec at all — every
/// site measuring fresh while the adjacent promise says an unhonourable spec
/// is refused.
fn budget_from_var(
    var: Result<String, std::env::VarError>,
    site: EffectSiteId,
) -> Option<std::time::Duration> {
    let raw = match var {
        Ok(raw) => raw,
        Err(std::env::VarError::NotPresent) => return None,
        Err(std::env::VarError::NotUnicode(raw)) => panic!(
            "UPSTROKE_RESIDUE_BUDGET_US is set but is not valid UTF-8 ({raw:?}), so it \
                 cannot be parsed. It will not be treated as unset."
        ),
    };
    match parse_budget_spec(&raw, site) {
        Ok(found) => found,
        Err(error) => panic!(
            "UPSTROKE_RESIDUE_BUDGET_US is not a spec this run can honour: {error:?}. \
                 Fix the spec or unset it; it will not be silently ignored."
        ),
    }
}

/// The environment read itself, kept to one line so nothing but the read is
/// untestable.
fn replayed_budget(site: EffectSiteId) -> Option<std::time::Duration> {
    budget_from_var(std::env::var("UPSTROKE_RESIDUE_BUDGET_US"), site)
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

/// How one sampled Git child ended.
///
/// The wait status is the **only** thing in this harness that the kill
/// changes, so it is the only place the kill can be observed. Everything
/// else — the spawn, the argv, the residue, its class, the recovery, the
/// evidence file — is identical whether the child was killed or ran to its
/// own end, which is exactly why `PR5-R4-001` could delete `child.kill()`
/// and keep the suite green on both platforms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LaunchEnd {
    /// The status carries this platform's signature of [`Child::kill`].
    ///
    /// [`Child::kill`]: std::process::Child::kill
    Killed,
    /// The child reached its own **successful** exit before the kill
    /// landed. Legal — the delay ladder deliberately reaches past the end
    /// of a fast run — and the reason the kill floor is asserted over the
    /// sampling as a whole rather than per sample.
    Completed,
    /// Neither: the sampled command failed on its own. Then what the
    /// classifier saw is the *fixture's* residue, not the kill's, and no
    /// count of kills over these samples means anything.
    Failed(Option<i32>),
}

/// Read a [`LaunchEnd`] off a wait status.
///
/// The signature is a **value** per platform, not the property
/// `!status.success()`: a command that merely failed also fails to succeed,
/// and reading that as a kill is how a kill-count keeps counting after the
/// kill is gone. The third arm exists so that such a command reddens the
/// suite instead of being miscounted.
fn launch_end(status: &std::process::ExitStatus) -> LaunchEnd {
    // The fingerprint is `fixture::died_by_kill`, not a second copy of it.
    // This file carried its own per-platform arms, byte-for-byte the ones in
    // `fixture.rs`, and `src/engine/topology/attempt/tests.rs` reads the
    // shared one: two spellings of one platform fact drift apart at whichever
    // of them a new platform is taught first, and the half that is not taught
    // goes on counting kills after the kill is gone.
    if died_by_kill(status) {
        LaunchEnd::Killed
    } else if status.success() {
        LaunchEnd::Completed
    } else {
        LaunchEnd::Failed(status.code())
    }
}

/// One Git child the sampler launched: what it ran, which rung of the delay
/// ladder its kill was **aimed at**, when a kill actually **fired** at it,
/// and how it ended.
///
/// `after` and `fired` are two different things, and `PR5-R5-001` is the
/// difference. `after` is the caller's parameter: it is recorded whatever
/// the sampler does with it, so a ladder of `after`s is a ladder of
/// *intentions* and stays a perfect one after the wait that realizes it is
/// deleted. `fired` is the clock, read inside [`SampledChild::kill`]: it
/// exists only if a kill ran at this child, and it moves when the wait
/// before the kill does.
///
/// `Clone` because [`kill_git_child`] hands the sample that launched the
/// child the same record it logs ([`SampleKill`]): the report of a failed
/// sample reads that, not the shared log by position.
#[derive(Clone)]
struct SampledLaunch {
    argv: Vec<String>,
    after: std::time::Duration,
    fired: Option<std::time::Duration>,
    /// What [`SampledChild::kill`] answered, when it answered an error.
    ///
    /// **`fired` says a kill ran at this child; it does not say the kill
    /// worked** (PR #136 pass 1, finding 4). The result was discarded at the
    /// call site with `let _ =`, so a shape whose kills all *failed* while its
    /// children exited normally passed its per-shape checks — every child was
    /// fired at, none was `Failed` — and another shape's successful kills
    /// satisfied the one global floor. The suite could then certify killing all
    /// four command shapes with one of them never killed. §7 asks a discard to
    /// be best-effort with a defined failure path, and **the path is
    /// observability, not an assertion**: the value is recorded here and
    /// printed beside the per-shape counts. Pass 3 showed why it cannot be
    /// asserted on — see the note at that printing.
    kill_error: Option<String>,
    end: LaunchEnd,
    /// How long after the child's reap every process it started was gone
    /// ([`SampledChild::wait`]): on Unix its whole process group
    /// (`fixture::await_group_end`), on Windows its job, once the job's
    /// active process count read 0.
    group_ended: std::time::Duration,
}

/// Every Git child the sampler actually launched, in order.
///
/// The independent observer of *launches and of their kills*.
/// `command_internal_sub_effects` freezes N per site and
/// `slice_contract.proof_tests[8]` names four commands, and both are claims
/// about what was spawned — while every assertion in the sampling test is
/// over `run.observed`, the list the loop **pushes to**, and over the
/// residues that list classifies into. Nothing counted a spawn. A run that
/// skipped one kill and pushed its observation anyway satisfied the length
/// assertion, the histogram total and the serialized `sampling_n` alike;
/// and a site that spawned another site's command left every count, class
/// and evidence record identical, because any Git child that leaves a
/// classifiable residue in the slot satisfies them all. Both were measured
/// surviving the whole suite.
///
/// Counting launches is only the first half, and `PR5-R4-001` is the
/// second: both live passages say the child is **killed**, and with
/// `child.kill()` deleted the sampler still spawned 4 × N children, still
/// classified a legal residue from each, still recovered and still wrote
/// the histogram — of *completion* residue, filed under the kill's name.
/// So each entry also carries how its child ended and at which rung of the
/// ladder the kill fired.
///
/// It has to be collected **here** and not at the call site: the edit that
/// drops a kill skips the call, so an observer beside the call would still
/// run and would count a launch that never happened.
///
/// Round 5 stopped one level short of that same rule, and `PR5-R5-001` and
/// `PR5-R5-002` are what it cost. Inside this function the *launch* is
/// observed and the *kill* was not: the parameter the kill was aimed at was
/// recorded beside the call, so deleting the wait left the record intact,
/// and the record was pushed after `wait()` for every child, so skipping the
/// kill for one of the four commands left the record intact too. The kill's
/// own record therefore has to be collected inside the kill, which is what
/// [`SampledChild`] is for.
static SAMPLED_LAUNCHES: std::sync::Mutex<Vec<SampledLaunch>> = std::sync::Mutex::new(Vec::new());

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

/// What [`kill_git_child`] recorded for the one child it launched, handed
/// back to its caller (in [`sample_site`], the sample that launched it):
/// the very record it handed to the recorder it was given (there, one that
/// pushes it to [`SAMPLED_LAUNCHES`]), and the child itself, reaped.
struct SampleKill {
    launch: SampledLaunch,
    /// The reaped child, kept so that [`report_sample`] can ask whether a
    /// process of the sample is alive ([`sample_alive`]): its process group
    /// on Unix, its job on Windows. The job stays open, and so can be
    /// counted, until this drops.
    child: SampledChild,
}

/// Launch the sampled Git child, wait out the rung `after` its kill is
/// aimed at ([`wait_out_rung`]), kill it, reap it, and build the launch's
/// record and hand it to `record`: the one function that does each of
/// those, for every sample. The record is built here, after the reap, and
/// handed to the recorder here, once.
///
/// The wait's clock (`elapsed`, read off the instant the child was
/// spawned), its sleeper (`sleep`) and the recorder (`record`) are
/// arguments so that a test can hand the sampler's own kill path a fake
/// clock, a fake sleeper and a recorder that pushes the launch to a `Vec`
/// the test owns, and fail when the wait stops going through
/// [`wait_out_rung`]:
/// `kill_git_child_waits_out_its_rung_on_the_clock_and_sleeper_it_is_given`.
///
/// What no test shows is that [`sample_site`] hands it the real clock
/// (`std::time::Instant::elapsed`), `std::thread::sleep` and a recorder
/// that pushes the launch to [`SAMPLED_LAUNCHES`]. An early clock there
/// fails the sampler's `fired >= after`, and a recorder that pushes the
/// launch anywhere but there fails its 4 × N launch count. A late clock
/// delays every kill. No assertion bounds one firing from above, so a
/// single late firing passes; a clock late enough that no kill lands fails
/// the kill floor (`killed > 0`).
fn kill_git_child(
    cwd: &Path,
    args: &[String],
    after: std::time::Duration,
    mut elapsed: impl FnMut(&std::time::Instant) -> std::time::Duration,
    sleep: impl FnMut(std::time::Duration),
    record: impl FnOnce(SampledLaunch),
) -> SampleKill {
    let mut child = SampledChild::spawn(cwd, args);
    wait_out_rung(after, || elapsed(&child.spawned), sleep);
    // Kept, not discarded. A kill can answer an error without anything being
    // wrong -- while the Windows kill was `Child::kill`, `TerminateProcess`
    // answered `ERROR_ACCESS_DENIED` for a child that had already exited --
    // so this is not an `expect`; what it is is evidence, and the per-shape
    // assertion pairs it with how the child ended.
    let kill_error = child.kill().err().map(|error| error.to_string());
    // Reaped rather than discarded: this status is the whole observation.
    let status = child.wait().expect("reap the sampled git child");
    let launch = SampledLaunch {
        argv: args.to_vec(),
        after,
        fired: child.fired,
        kill_error,
        end: launch_end(&status),
        group_ended: child.group_ended.unwrap_or_default(),
    };
    record(launch.clone());
    SampleKill { launch, child }
}

/// How close to its rung [`wait_out_rung`] stops sleeping and spins on the
/// clock. It is wider than the lateness measured. On hosted macOS on
/// 2026-11-27 (run 46020861627, job 140579863888) the wait before each of
/// the 32 kills of `sampled_git_child_kills_every_residue_classified_and_recovered`
/// was `std::thread::sleep(after)`, and every kill fired late. The job
/// measured each kill's lateness, 2.48 to 148.31 ms after its rung, read in
/// [`SampledChild::kill`] after the wait had returned. It did not show when
/// the sleeps returned: a sleep that returned on time, followed by a pause
/// before the reading, reads the same as a late sleep. Why the kills fired
/// late is not established.
const RUNG_SPIN_WITHIN: std::time::Duration = std::time::Duration::from_millis(250);

/// Return once `elapsed()` reads `after` or later: the rung a sampled kill
/// is aimed at, waited out on the clock rather than on a sleep's return.
///
/// While more than [`RUNG_SPIN_WITHIN`] is left it sleeps for what is left
/// less that margin, planned from a fresh reading. The margin covers two
/// things together: any pause between that reading and the sleep planned
/// from it, and that sleep's overshoot. A sleep returns short of the rung
/// when the two, counted from that reading, come to less than the margin.
/// Past that, the kill fires late by the excess, as a thread preempted in
/// the spin does. On a fake clock, the wait for a rung of 735.527593 ms
/// returned 18.311690 ms past it after a 120 ms pause before its sleep and
/// an overshoot of 148.311690 ms ([`RUNG_TEST_OVERSHOOT`]). On this file's
/// fake clock ([`on_a_fake_clock`]), with an overshoot of exactly 250 ms,
/// the wait returned 1 µs past the rung: the reading's own tick
/// ([`RUNG_TEST_TICK`]).
///
/// Inside the margin it spins, on `std::hint::spin_loop` and not on
/// `std::thread::yield_now`, which hands the core away and gets it back
/// when the scheduler pleases, as a sleep does. It reads `elapsed()` afresh
/// after every sleep and every spin, and returns at the first reading at or
/// past `after`.
///
/// What it cannot do. A thread paused between a reading and the sleep
/// planned from it for longer than the margin leaves after the sleep's
/// overshoot, or preempted inside the margin, while it spins or between
/// its last reading and the kill, still fires late: the wait cannot see
/// time that passes between a reading and the sleep's start, and the spin
/// keeps the core only for as long as the scheduler leaves it there. And on
/// one core the spin delays the child it times: for up to the whole margin
/// on every rung, the parent spins on the core the child needs.
///
/// `fixture::KillableGitChild::run_until` is not this wait. It reaps before
/// it decides and sends no kill to a child already gone, which the
/// sampler's exact per-command firing count forbids, and it sleeps to
/// within 4 ms of its aim, less than the 148.31 ms by which the macOS job's
/// latest kill was late. `elapsed` and `sleep` are arguments so that the
/// tests in `residue_and_locks` and `kill_git_child_waits_out_its_rung_on_the_clock_and_sleeper_it_is_given`
/// below can hand this a fake clock and a fake sleeper.
fn wait_out_rung(
    after: std::time::Duration,
    mut elapsed: impl FnMut() -> std::time::Duration,
    mut sleep: impl FnMut(std::time::Duration),
) {
    loop {
        let now = elapsed();
        if now >= after {
            return;
        }
        let left = after - now;
        if left > RUNG_SPIN_WITHIN {
            sleep(left - RUNG_SPIN_WITHIN);
        } else {
            std::hint::spin_loop();
        }
    }
}

/// How far each reading of the [`wait_out_rung`] tests' fake clock moves it
/// on, so that a spin ends: 1 µs, the unit the sampler prints its ladder
/// in, and far under the 2.48 ms by which the least late of the macOS job's
/// 32 kills fired after its rung.
const RUNG_TEST_TICK: std::time::Duration = std::time::Duration::from_micros(1);

/// How late the fake clock's sleeps return: 148.311690 ms, a test input
/// taken from the lateness of the latest of the macOS job's 32 kills, which
/// fired 148.31 ms after its rung. It is not a measured sleep: the job
/// measured when its kills fired, not when its sleeps returned
/// ([`RUNG_SPIN_WITHIN`]).
const RUNG_TEST_OVERSHOOT: std::time::Duration = std::time::Duration::from_nanos(148_311_690);

/// What [`wait_out_rung`] did on the fake clock of [`on_a_fake_clock`],
/// run there directly ([`wait_out_rung_on_a_fake_clock`]) or by
/// [`kill_git_child`].
struct RungWait {
    /// Every reading it took of the clock, in order.
    readings: Vec<std::time::Duration>,
    /// Every sleep it asked for, in order.
    sleeps: Vec<std::time::Duration>,
}

impl RungWait {
    /// Assert that the wait returned at its first reading at or past
    /// `rung`. The fake clock refuses a reading taken after one at or past
    /// the rung, so every reading before the last was short of it; this
    /// asserts that there was a last reading, and that it was at or past
    /// the rung.
    #[track_caller]
    fn assert_returned_at_first_reading_past(&self, rung: std::time::Duration) {
        let Some(last) = self.readings.last() else {
            panic!(
                "the wait for {rung:?} returned without reading the clock, after asking for \
                 the sleeps {:?}",
                self.sleeps
            );
        };
        assert!(
            *last >= rung,
            "the wait for {rung:?} returned at its reading {last:?}, short of the rung, after \
             {} readings and the sleeps {:?}",
            self.readings.len(),
            self.sleeps
        );
    }
}

/// A fake clock whose first reading is `start`, for a wait on `rung`: it
/// hands `body` a reading of the clock and a sleeper, and returns every
/// reading taken and every sleep asked for. The reading reads the clock,
/// then moves it on by [`RUNG_TEST_TICK`]; the sleeper records each
/// duration it is asked for and moves the clock on by that much plus
/// `overshoot`, how late the sleep returns. That is a test input and not a
/// measured sleep: the tests here pass [`RUNG_TEST_OVERSHOOT`], taken from
/// the lateness of the macOS job's latest kill.
///
/// Each refuses, with a panic, what a wait on this clock never does. A
/// reading taken after one at or past the rung: the wait should have
/// returned, and one that never does would read for ever. A sleep asked
/// with no reading of this clock since the last sleep, or since the start:
/// the wait asking it ignores the clock it was given, and fails at once
/// rather than asking this sleeper for sleeps that pass no time on the
/// clock it reads.
fn on_a_fake_clock<B>(
    rung: std::time::Duration,
    start: std::time::Duration,
    overshoot: std::time::Duration,
    body: B,
) -> RungWait
where
    B: FnOnce(&mut dyn FnMut() -> std::time::Duration, &mut dyn FnMut(std::time::Duration)),
{
    let clock = std::cell::Cell::new(start);
    // Whether the clock has been read since the last sleep, or since the
    // start.
    let read_since_sleep = std::cell::Cell::new(false);
    let mut readings: Vec<std::time::Duration> = Vec::new();
    let mut sleeps: Vec<std::time::Duration> = Vec::new();
    body(
        &mut || {
            let now = clock.get();
            if let Some(passed) = readings.last().filter(|last| **last >= rung) {
                panic!(
                    "the wait read the clock again, at {now:?}, after its reading {passed:?} \
                     was at or past its rung {rung:?}"
                );
            }
            readings.push(now);
            read_since_sleep.set(true);
            clock.set(now + RUNG_TEST_TICK);
            now
        },
        &mut |asked| {
            if !read_since_sleep.replace(false) {
                let since = match sleeps.last() {
                    Some(last) => format!("its last sleep, of {last:?}"),
                    None => "the start".to_owned(),
                };
                panic!(
                    "the wait asked to sleep {asked:?} with no reading of the fake clock since \
                     {since}: it ignores the clock it was given"
                );
            }
            sleeps.push(asked);
            clock.set(clock.get() + asked + overshoot);
        },
    );
    RungWait { readings, sleeps }
}

/// Run [`wait_out_rung`] for `rung` on the fake clock of
/// [`on_a_fake_clock`], whose first reading is `start` and whose sleeps
/// return `overshoot` late.
fn wait_out_rung_on_a_fake_clock(
    rung: std::time::Duration,
    start: std::time::Duration,
    overshoot: std::time::Duration,
) -> RungWait {
    on_a_fake_clock(rung, start, overshoot, |reading, sleeper| {
        wait_out_rung(rung, reading, sleeper);
    })
}

/// [`kill_git_child`], the sampler's own kill path, waits out its rung
/// through [`wait_out_rung`], on the clock and the sleeper it is handed. A
/// real `git --version` child is aimed at a rung of 735.527593 ms, on a fake
/// clock at zero whose sleeps return [`RUNG_TEST_OVERSHOOT`] late (a test
/// input, not a measured sleep): the wait sleeps once, on the fake sleeper,
/// for the rung less the 250 ms margin, and returns at its first reading of
/// the fake clock at or past the rung; and the one launch is handed to the
/// recorder it is given, which pushes it to a `Vec` the test owns, aimed at
/// that rung and fired at.
///
/// Three regressions of the kill path fail here. A sleep of the whole rung
/// put back in place of the wait asks the fake sleeper for nothing. A wait
/// on the child's own clock asks it for a sleep before any reading of the
/// fake clock, which it refuses at once. A launch pushed to the sampler's
/// own log in place of the recorder leaves the test's `Vec` empty. The
/// three tests in `residue_and_locks` (`a_rung_inside_the_spin_margin_is_never_slept`,
/// `a_sleep_that_overshoots_inside_the_margin_does_not_make_the_kill_late`,
/// `a_rung_already_passed_returns_without_waiting`) drive [`wait_out_rung`] itself, and stayed green with
/// the first.
///
/// The 735.527593 ms pass on the fake clock alone, so the launch's `fired`,
/// which [`SampledChild::kill`] reads off the real clock, is asserted to be
/// there and not when. Nothing is asserted of how the child ended either:
/// the kill races `git --version`'s own exit.
#[test]
fn kill_git_child_waits_out_its_rung_on_the_clock_and_sleeper_it_is_given() {
    let tree = scratch("sampled-git-rung-wait");
    let args = ["--version".to_string()];
    // A log of its own: the sampler's is asserted to hold exactly the 4 × N
    // launches of its four sites.
    let mut launches: Vec<SampledLaunch> = Vec::new();
    let rung = std::time::Duration::from_nanos(735_527_593);
    let wait = on_a_fake_clock(
        rung,
        std::time::Duration::ZERO,
        RUNG_TEST_OVERSHOOT,
        |reading, sleeper| {
            kill_git_child(
                tree.path(),
                &args,
                rung,
                |_| reading(),
                sleeper,
                |launch| launches.push(launch),
            );
        },
    );
    // What was left at the first reading, the whole rung, less the 250 ms
    // margin: a number, for the reason
    // `a_rung_inside_the_spin_margin_is_never_slept` gives.
    assert_eq!(
        wait.sleeps,
        [std::time::Duration::from_nanos(485_527_593)],
        "kill_git_child's wait for {rung:?} from a fake clock at zero sleeps once, on the \
         sleeper it is handed, for the rung less the 250 ms margin"
    );
    wait.assert_returned_at_first_reading_past(rung);
    let [launch] = launches.as_slice() else {
        panic!(
            "kill_git_child handed {} launches to the recorder it was given, not one",
            launches.len()
        );
    };
    assert_eq!(
        launch.after, rung,
        "the launch kill_git_child logged is aimed at the rung it was handed"
    );
    assert!(
        launch.fired.is_some(),
        "kill_git_child logged a launch it never fired at"
    );
}

/// Which of [`recover_sample`]'s two removals refused, with its error.
///
/// Returned rather than panicked on inside the recovery, so that the panic
/// `sample_site` raises can carry the report it took before the recovery
/// deleted the slot.
#[derive(Debug)]
enum RecoveryRefused {
    Forced(UpstrokeError),
    Intent(UpstrokeError),
}

/// The tabled recovery for whatever the sample left: forced removal of the
/// worktree and its intent, which is the before-phase action every
/// `Internal` residue routes to and is idempotent for the other two.
///
/// It runs under [`WriterProof::NoWriterAlive`], which [`SampledChild::wait`]
/// established on each platform before it: on Unix the child's process group
/// awaited empty, on Windows its job, until no process in it was active.
///
/// `Ok` says whether the slot and its registration are gone; `Err` is a
/// removal that refused.
fn recover_sample(fixture: &Fixture, slot: &Slot) -> Result<bool, RecoveryRefused> {
    // Every process the sampled child started is gone before this runs —
    // the child reaped and everything it started, `git worktree add`'s own
    // `reset --hard` among them, dead. On Unix that is its whole process
    // group, every member dead and reaped (`fixture::await_group_end`; until
    // PR10's round 5 the leader alone was killed and reaped here, and CI's
    // macOS leg at `869e336a` met the member still writing: `PR136`'s first
    // fingerprint). On Windows it is its job, terminated whole and polled
    // until its active process count was 0 (`SampledChild::wait`); until the
    // job the direct child alone was killed there, and a writer it started
    // could outlive the reap. So no writer of the execution root is alive:
    // the proof under which a registration the kill left naming nothing is
    // passed over rather than refused.
    fixture
        .manager
        .remove_worktree_proving(&mut NoHooks, slot, WriterProof::NoWriterAlive)
        .map_err(RecoveryRefused::Forced)?;
    fixture
        .manager
        .remove_intent(&mut NoHooks, slot)
        .map_err(RecoveryRefused::Intent)?;
    let path = fixture.manager.slot_path(slot);
    Ok(!path.exists()
        && !fixture
            .manager
            .worktree_records()
            .expect("records")
            .iter()
            .any(|record| canonical_prefix(record.path()).ok() == canonical_prefix(&path).ok()))
}

/// The most of a sample's `HEAD` reflog [`report_sample`] prints: all of a
/// reflog this long or shorter, and the last this many bytes of a longer one.
const REPORTED_REFLOG_BYTES: usize = 4096;

/// What one sample left, in words a red run can be read by
/// (`CI-FLAKE-WINDOWS-SAMPLER-FSCK-TORN-REFLOG`, whose guard asks for it).
///
/// That finding holds three readings of a classifier refusal the logs could
/// not tell apart — the kill reached Git mid-append; it reached only part of
/// Git's tree, which ran on; the kill never landed — because each sample's
/// kill error and [`LaunchEnd`] sat in [`SAMPLED_LAUNCHES`], read only after
/// every site passed, and nothing recorded the reflog or whether a process of
/// the sample was alive. So the report holds:
///
/// 1. what [`kill_git_child`] recorded for this sample's own child: when the
///    kill fired against the rung it was aimed at, its error or none, its
///    [`LaunchEnd`] and how long its group outlived the leader's reap;
/// 2. whether a process of the sample is alive now ([`sample_alive`]);
/// 3. the bytes of the slot's `HEAD` reflog ([`head_reflog`]);
/// 4. for each object id `refusal` names after `invalid reflog entry `,
///    whether the fixture's base repository has it ([`object_presence`]).
///
/// `sample_site` takes it once per sample, after the classifier and before
/// the recovery, which deletes the slot; it prints it only when the
/// classifier refused or the recovery failed, so a green run prints what it
/// printed before. It reads and never writes: `git rev-parse`, a file read,
/// `kill(-pgid, 0)` on Unix or the job's accounting on Windows, and
/// `git cat-file -e`.
fn report_sample(
    fixture: &Fixture,
    slot: &Path,
    kill: &SampleKill,
    refusal: Option<&str>,
) -> String {
    // First, so "now" is as near the classifier's run as the report gets.
    let alive = sample_alive(&kill.child);
    let launch = &kill.launch;
    let fired = match launch.fired {
        Some(fired) if fired >= launch.after => format!(
            "fired {fired:?}, {:?} past the {:?} rung it was aimed at",
            fired - launch.after,
            launch.after
        ),
        Some(fired) => format!(
            "fired {fired:?}, {:?} BEFORE the {:?} rung it was aimed at",
            launch.after - fired,
            launch.after
        ),
        None => format!("never fired (aimed at {:?})", launch.after),
    };
    let mut lines = vec![
        format!("report of the sample at {}:", slot.display()),
        format!(
            "  kill: {fired}; kill error: {}; end: {:?}; group gone {:?} after the leader's reap",
            launch.kill_error.as_deref().unwrap_or("none"),
            launch.end,
            launch.group_ended
        ),
        format!("  alive: {alive}"),
        format!("  HEAD reflog: {}", head_reflog(slot)),
    ];
    for id in refusal.map(reflog_entry_ids).unwrap_or_default() {
        lines.push(format!(
            "  object {id}: {}",
            object_presence(&fixture.base, &id)
        ));
    }
    lines.join("\n")
}

/// Whether a process of the sample whose child is `child` is alive at this
/// moment, in [`report_sample`]'s words.
///
/// On Unix the child led a group of its own, and every process Git started
/// is in it, so the question is [`super::fixture::group_has_a_member`]'s.
/// On Windows the child ran in a job of its own, and every process Git
/// started is in that, so the answer is the job's active process count; a
/// count that cannot be read is said as that, never as no.
fn sample_alive(child: &SampledChild) -> String {
    let pgid = child.pgid();
    #[cfg(unix)]
    {
        if super::fixture::group_has_a_member(pgid) {
            format!("yes: process group {pgid} still has a member")
        } else {
            format!("no: process group {pgid} has no member")
        }
    }
    #[cfg(windows)]
    {
        match child.child.active_processes() {
            Ok(0) => format!("no: the job of pid {pgid} has an active process count of 0"),
            Ok(active) => {
                format!("yes: the job of pid {pgid} has an active process count of {active}")
            }
            Err(error) => {
                format!("not answered: the job of pid {pgid} could not be counted: {error}")
            }
        }
    }
}

/// The bytes of the `HEAD` reflog of the worktree at `slot`, located with
/// `git rev-parse --git-path logs/HEAD` run there, printed with
/// `escape_ascii` so a torn line shows exactly as it is: all of it up to
/// [`REPORTED_REFLOG_BYTES`], else its last that many. "absent" when the slot
/// or the file does not exist; any other failure is said as itself.
///
/// A slot with no `.git` of its own — a killed `worktree add` can leave one —
/// is "absent" too, before Git is asked: Git would search the directories
/// above it and could answer with another repository's reflog.
fn head_reflog(slot: &Path) -> String {
    match slot.try_exists() {
        Ok(true) => {}
        Ok(false) => return format!("absent: there is no slot at {}", slot.display()),
        Err(error) => return format!("not read: the slot could not be inspected: {error}"),
    }
    match fs::symlink_metadata(slot.join(".git")) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return format!("absent: the slot at {} has no .git", slot.display());
        }
        Err(error) => return format!("not read: the slot's .git could not be inspected: {error}"),
    }
    let output = git_out(slot, &["rev-parse", "--git-path", "logs/HEAD"]);
    if !output.status.success() {
        return format!(
            "not located: `git rev-parse --git-path logs/HEAD` ended {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    // Git's answer stays bytes, less the run of `\r` and `\n` that ends it: a
    // path is never assumed to be UTF-8 (§8), and on Unix any bytes are one.
    let mut located = output.stdout.as_slice();
    while let [rest @ .., b'\r' | b'\n'] = located {
        located = rest;
    }
    let Ok(located) = super::parsers::decode_path(located) else {
        return "not located: `git rev-parse --git-path logs/HEAD` printed a path that is not \
                UTF-8"
            .to_owned();
    };
    // Relative to the directory it ran in when it is not absolute, and
    // `join` keeps an absolute one as it is.
    let file = slot.join(located);
    match fs::read(&file) {
        Ok(bytes) => {
            let shown = &bytes[bytes.len().saturating_sub(REPORTED_REFLOG_BYTES)..];
            let extent = if shown.len() == bytes.len() {
                format!("all {} bytes", bytes.len())
            } else {
                format!("the last {} of {} bytes", shown.len(), bytes.len())
            };
            format!(
                "{extent} of {}: \"{}\"",
                file.display(),
                shown.escape_ascii()
            )
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            format!("absent: there is no file at {}", file.display())
        }
        Err(error) => format!("not read: {}: {error}", file.display()),
    }
}

/// Every object id `refusal` names after `invalid reflog entry ` — fsck's
/// words for a reflog entry naming an object it did not find — once each, in
/// order: the hex digits that follow, when there are 40 (SHA-1) or 64
/// (SHA-256) of them.
fn reflog_entry_ids(refusal: &str) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for rest in refusal.split("invalid reflog entry ").skip(1) {
        let digits = rest.bytes().take_while(u8::is_ascii_hexdigit).count();
        // Hex digits are ASCII, so `digits` is a character boundary.
        let id = &rest[..digits];
        if matches!(digits, 40 | 64) && !ids.iter().any(|seen| seen == id) {
            ids.push(id.to_owned());
        }
    }
    ids
}

/// Whether `git cat-file -e <id>` finds the object in the repository at
/// `base`: "present" for its success, "missing" for its exit 1 with nothing
/// on stderr, which is how it answers a well-formed id it does not have, and
/// any other end said as itself.
fn object_presence(base: &Path, id: &str) -> String {
    let output = git_out(base, &["cat-file", "-e", id]);
    if output.status.success() {
        return "present".to_owned();
    }
    if output.status.code() == Some(1) && output.stderr.is_empty() {
        return "missing".to_owned();
    }
    format!(
        "not answered: `git cat-file -e` ended {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    )
}

/// [`report_sample`] names what a failed sample left, each field of it: a
/// slot built as `sample_site` builds one for `Object.ProposalCherryPick`,
/// whose `HEAD` reflog ends in a torn line naming an object no repository
/// holds, reported with a kill record and a refusal handed to it.
///
/// The reflog is written where the store binds the worktree's registration
/// (`registration_of`), not where the report looks for it, so a report that
/// read another reflog misses these bytes. The alive answer is asked twice,
/// of a child spawned as a sampled child is that waits on its stdin, and
/// then of the same child once it has ended, so neither a constant answer
/// nor a dropped one passes: on Unix it is the child's process group that
/// is asked, on Windows its job's active process count.
#[test]
fn the_census_sample_report_names_what_a_failed_sample_left() {
    let site = EffectSiteId::Object(ObjectSite::ProposalCherryPick);
    let fixture = Fixture::created("sample-report");
    let slot = sample_slot(site, &fixture, 0);
    fixture
        .manager
        .write_intent(&mut NoHooks, &slot)
        .expect("intent");
    let path = fixture.manager.slot_path(&slot);
    fixture
        .manager
        .add_worktree(&mut NoHooks, &slot, &fixture.head)
        .expect("worktree");
    populate_for_sampling(site, &path);
    let reflog_file = super::fixture::registration_of(&fixture.manager, &path)
        .join("logs")
        .join("HEAD");

    let zero = "0".repeat(40);
    let missing = "0123456789abcdef0123456789abcdef01234567";
    let head = &fixture.head;
    // The last line is torn mid-entry, without its newline.
    let reflog = format!(
        "{zero} {head} upstroke tests <tests@upstroke.local> 1700000000 +0000\treset: moving to \
         {head}\n{head} {missing} upstroke tests <tests@upstr"
    );
    write_file(&reflog_file, reflog.as_bytes());

    // A child that lives until its stdin closes, spawned as a sampled child
    // is: in a process group of its own on Unix, in a job of its own on
    // Windows.
    let mut waiting = SampledChild::command(
        SampledChild::program(),
        &path,
        &["cat-file".to_owned(), "--batch".to_owned()],
    );
    waiting.stdin(Stdio::piped());
    let live = SampledChild::spawn_command(waiting);
    let pgid = live.pgid();
    let mut kill = SampleKill {
        launch: SampledLaunch {
            argv: sampled_command(site, &fixture, &slot).0,
            after: std::time::Duration::from_millis(3),
            fired: Some(std::time::Duration::from_millis(5)),
            kill_error: Some("a kill error handed to the report".to_owned()),
            end: LaunchEnd::Failed(Some(7)),
            group_ended: std::time::Duration::from_micros(250),
        },
        child: live,
    };
    // fsck's words, naming the missing object twice, a present one once, and
    // a run of hex digits too short to be an id.
    let refusal = format!(
        "`git fsck --unreachable` failed (exit code 2): error: worktrees/s0/HEAD: invalid \
         reflog entry {missing}\nerror: worktrees/s0/HEAD: invalid reflog entry {head}\n\
         error: worktrees/s0/HEAD: invalid reflog entry {missing}\nerror: invalid reflog \
         entry abc123"
    );

    // The file is not compared by name: Git may spell the path it prints
    // otherwise than the store binds it (a resolved `/private/var` on macOS,
    // `/` for `\` on Windows). These bytes are this reflog's alone, and the
    // closing quote right after them is the torn line's end.
    let report = report_sample(&fixture, &path, &kill, Some(&refusal));
    assert!(
        report.contains(&format!("all {} bytes of ", reflog.len()))
            && report.contains(&format!(": \"{}\"", reflog.as_bytes().escape_ascii())),
        "the report holds the reflog's bytes, its torn last line exactly as it is: {report}"
    );
    assert!(
        report.contains(&format!("object {missing}: missing")),
        "the report says the id the refusal names is missing: {report}"
    );
    assert!(
        report.contains(&format!("object {head}: present")),
        "the report says an id the refusal names that the repository holds is present: {report}"
    );
    assert_eq!(
        (
            report.matches(&format!("object {missing}")).count(),
            report.matches("object ").count()
        ),
        (1, 2),
        "each 40-digit id the refusal names is reported once, and nothing shorter is: {report}"
    );
    assert!(
        report.contains("kill error: a kill error handed to the report;"),
        "the report holds the kill error it was handed: {report}"
    );
    assert!(
        report.contains(&format!("end: {:?};", LaunchEnd::Failed(Some(7)))),
        "the report holds the LaunchEnd it was handed: {report}"
    );
    assert!(
        report.contains(&format!(
            "fired {:?}, {:?} past the {:?} rung it was aimed at",
            std::time::Duration::from_millis(5),
            std::time::Duration::from_millis(2),
            std::time::Duration::from_millis(3)
        )),
        "the report holds when the kill fired against its rung: {report}"
    );
    // On Windows the count is git's to make, so only that it is a "yes" with
    // a count is asserted while the child lives.
    let alive_while_live = if cfg!(unix) {
        format!("alive: yes: process group {pgid} still has a member")
    } else {
        format!("alive: yes: the job of pid {pgid} has an active process count of ")
    };
    assert!(
        report.contains(&alive_while_live),
        "the report answers whether a process of the sample is alive: {report}"
    );

    drop(kill.child.child.stdin.take());
    // The sampler's own wait: the reap, then the group (Unix) or the job
    // (Windows) awaited empty within `fixture::GROUP_END_BOUND`.
    let status = kill.child.wait().expect("reap the waiting git child");
    assert!(status.success(), "the waiting child ended {status:?}");
    let ended = report_sample(&fixture, &path, &kill, None);
    let alive_once_ended = if cfg!(unix) {
        format!("alive: no: process group {pgid} has no member")
    } else {
        format!("alive: no: the job of pid {pgid} has an active process count of 0")
    };
    assert!(
        ended.contains(&alive_once_ended),
        "the alive answer is asked when the report is made: {ended}"
    );
    assert!(
        !ended.contains("object "),
        "without a refusal no object is named: {ended}"
    );

    // A reflog longer than the bound: its last bytes only.
    let long = [
        b"FIRST-BYTES".as_slice(),
        [b'x'; REPORTED_REFLOG_BYTES].as_slice(),
    ]
    .concat();
    write_file(&reflog_file, &long);
    let report = report_sample(&fixture, &path, &kill, None);
    assert!(
        report.contains(&format!(
            "the last {REPORTED_REFLOG_BYTES} of {} bytes of ",
            long.len()
        )) && report.contains(&format!(
            ": \"{}\"",
            long[long.len() - REPORTED_REFLOG_BYTES..].escape_ascii()
        )) && !report.contains("FIRST-BYTES"),
        "a longer reflog is reported by its last {REPORTED_REFLOG_BYTES} bytes: {report}"
    );

    let recovered = recover_sample(&fixture, &slot);
    assert!(
        matches!(recovered, Ok(true)),
        "the slot recovers: {recovered:?}"
    );
    let gone = report_sample(&fixture, &path, &kill, None);
    assert!(
        gone.contains(&format!(
            "HEAD reflog: absent: there is no slot at {}",
            path.display()
        )),
        "a slot the recovery removed is reported absent: {gone}"
    );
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
        .remove_execution_root(&mut hooks)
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

/// The index a worktree-inspecting **read** leaves behind, so a test can say
/// what a classification wrote.
fn worktree_index(path: &Path) -> Vec<u8> {
    let index = git_dir_of(path)
        .expect("inspect the git directory")
        .expect("a linked worktree has one")
        .join("index");
    fs::read(&index).expect("the index file")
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

/// How a name is planted for the table below.
#[derive(Clone, Copy)]
enum Planted {
    File,
    Directory,
}

/// The paths this git's own `prune -n` names as stale temporaries — "Removing
/// stale temporary file …" and "… directory …" — with `\` read as `/` so a
/// Windows spelling of the store compares the same.
fn prune_names(repository: &Path) -> Vec<String> {
    let output = git_out(repository, &["prune", "-n"]);
    assert!(
        output.status.success(),
        "git prune -n: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            line.strip_prefix("Removing stale temporary file ")
                .or_else(|| line.strip_prefix("Removing stale temporary directory "))
        })
        .map(|path| path.replace('\\', "/"))
        .collect()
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

/// Reserve an absent pair, independently of the fixture's timestamp-dependent
/// object names. Checking both spellings also works on case-sensitive stores.
fn unused_alphabetic_fan_out_pair(objects: &Path) -> (PathBuf, PathBuf) {
    for prefix in 0_u8..=255 {
        let name = format!("{prefix:02x}");
        let upper_name = name.to_ascii_uppercase();
        if name == upper_name {
            continue;
        }
        let lower = objects.join(name);
        let upper = objects.join(upper_name);
        let absent = [&lower, &upper]
            .into_iter()
            .all(|path| match fs::symlink_metadata(path) {
                Ok(_) => false,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
                Err(error) => panic!("inspect unused fan-out {}: {error}", path.display()),
            });
        if absent {
            return (lower, upper);
        }
    }
    panic!("the small fixture must leave an unused alphabetic fan-out pair");
}

/// The declaration under which
/// `the_temporary_object_scan_resolves_case_aliases_as_the_filesystem_does`
/// *requires* its native casefold branch rather than observing it. Set to
/// `1`, it says that the temporary directory this suite runs under folds
/// case: of the steps that run the full suite, `ci.yml` sets it on the
/// `macos-latest` test shard step and on the suite step of `test-windows-hosted`,
/// which runs the Windows suite on `windows-latest`; the capture steps in
/// `build-tests-macos` and `build-tests-windows` (ahead of the shards) carry
/// the same map. Unset, empty, or anything but `1`, the test
/// asserts the scan against whatever the filesystem does.
const TEMP_FOLDS_CASE: &str = "UPSTROKE_TEST_TEMP_FOLDS_CASE";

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

/// A failed attempt of a contract witness, numbered, so that a refusal's text
/// can be checked against the attempt it carries.
fn attempt_failed(number: u32) -> UpstrokeError {
    UpstrokeError::Git {
        message: format!("attempt {number} failed"),
    }
}

/// A key no other test's access shares: R-X and `CONTENDED_ATTEMPTS` are keyed
/// by the common git dir as the caller passes it. The guard keeps it unique.
fn contract_key(tag: &str) -> (crate::rundir::scratch_tree::ScratchTree, PathBuf) {
    let tree = scratch(tag);
    let key = tree.path().join("common");
    (tree, key)
}

/// The message of a registry refusal, or a panic naming what came instead.
fn registry_refusal<T: std::fmt::Debug>(result: Result<T, UpstrokeError>, what: &str) -> String {
    match result {
        Err(UpstrokeError::RegistryRefused { message }) => message,
        other => panic!("{what}: expected a registry refusal, got {other:?}"),
    }
}

/// The real-time containment of a contract witness whose access runs on its
/// repository's [`super::RegistryClock`] (the record's §9.33, B16): a stated,
/// generous bound on wall time, checked at each step the witness sees and at
/// its end, and never its oracle. That clock moves only when the witness, or a
/// wait its access asks for, moves it, so an access that went round with
/// neither would never reach its deadline on it; this turns that into a
/// failure. It is wall time, so a stall of the host longer than it fails the
/// witness too.
const CLOCK_CONTAINMENT: std::time::Duration = std::time::Duration::from_secs(60);

/// Fail a witness on a [`super::RegistryClock`] once [`CLOCK_CONTAINMENT`] of
/// wall time has passed since `since`, naming the `step` it had reached.
fn contained(since: std::time::Instant, step: &str) {
    let ran = since.elapsed();
    assert!(
        ran < CLOCK_CONTAINMENT,
        "{step}: {ran:?} of wall time, past the containment of {CLOCK_CONTAINMENT:?}, which \
         is not this witness's oracle"
    );
}

/// The `pause_for` of a witness on `clock`: each wait its access asks for
/// moves the clock by the wait's length and sleeps nothing, inside the
/// witness's containment.
fn clock_pause(
    clock: &super::RegistryClock,
    since: std::time::Instant,
) -> impl FnMut(std::time::Duration) -> Result<(), UpstrokeError> + '_ {
    move |pause| {
        contained(since, "a wait");
        clock.advance(pause);
        Ok(())
    }
}

/// Whether the clock table holds an entry for `common_git_dir`, read from the
/// table itself. A reading through `registry_now` cannot tell: an entry left
/// behind still reads ahead of the monotonic clock once the test has moved it
/// on (B17-1, the record's §9.34).
fn clock_entry_stands(common_git_dir: &Path) -> bool {
    super::REGISTRY_CLOCKS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .contains_key(common_git_dir)
}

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

/// Wait, with a watchdog, until an access over `common_git_dir` has answered
/// `Attempt` more times than `before`: the handshake a test uses to change the
/// store only after an access has failed on it at least once.
fn await_contended(common_git_dir: &Path, before: usize) -> usize {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        let now = contended_attempts(common_git_dir);
        if now > before {
            return now;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "no access over {} answered `Attempt` within 60 s",
            common_git_dir.display()
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// Runs `act` once, at the `Before` phase of `site`: after the add's gate
/// (its `revalidate`, whose list would meet a tear first) and before the
/// destination step and Git's add — where another process's registry write in
/// flight meets the add itself.
struct AtBefore<F: FnMut()> {
    site: EffectSiteId,
    act: Option<F>,
}

impl<F: FnMut()> AtBefore<F> {
    fn new(site: EffectSiteId, act: F) -> Self {
        Self {
            site,
            act: Some(act),
        }
    }
}

impl<F: FnMut()> EffectHooks for AtBefore<F> {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        if site == self.site && phase == HookPhase::Before {
            if let Some(mut act) = self.act.take() {
                act();
            }
        }
        Injection::Proceed
    }

    fn refusal_cause(&self) -> Option<String> {
        None
    }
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

/// The store's own registrations, for a before-and-after comparison: each
/// entry's name and the bytes of every file in it.
fn store_listing(fixture: &Fixture) -> std::collections::BTreeMap<String, Vec<u8>> {
    let store = fixture.manager.common_git_dir().join("worktrees");
    let mut listing = std::collections::BTreeMap::new();
    let Ok(entries) = fs::read_dir(&store) else {
        return listing;
    };
    for entry in entries {
        let entry = entry.expect("a store entry");
        for file in fs::read_dir(entry.path())
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
        {
            let name = format!(
                "{}/{}",
                entry.file_name().to_string_lossy(),
                file.file_name().to_string_lossy()
            );
            listing.insert(name, fs::read(file.path()).unwrap_or_default());
        }
    }
    listing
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

/// T6 at the Rust level: an add whose own registry phase fails once, naming
/// the add's own entry, before Git takes its destination over, and then can
/// pass. Git's prune of an add's entry before its `locked` exists is that
/// failure ("could not open '.git/worktrees/<name>/locked' for writing"),
/// executed at the Git level by design rounds 6 and 7 (`prune-own`); it needs a
/// pause inside Git, so the suite reproduces the class with the store refusing
/// the add's entry once ("could not create directory of
/// '.git/worktrees/<name>'"). The destination is untouched, so the add is
/// attempted again, and the store is made writable again only after the add
/// has failed once (the handshake). The add waits to the production deadline
/// (the record's §9.31, B14).
#[cfg(unix)]
#[test]
fn an_add_whose_own_entry_cannot_be_made_once_succeeds_on_a_later_attempt() {
    let fixture = Fixture::created("registry-own-entry-once");
    let _deadline = super::RegistryDeadline::hold(
        fixture.manager.common_git_dir(),
        PRODUCTION_REGISTRY_DEADLINE,
    );
    let _alpha = fixture.add_task(&mut NoHooks, "alpha", 1);
    let beta = fixture.task("beta", 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &beta)
        .expect("the intent");
    let store = fixture.manager.common_git_dir().join("worktrees");
    let common = fixture.manager.common_git_dir().to_path_buf();
    let before = contended_attempts(&common);
    let restore = unwritable(&store);
    let restorer = {
        let common = common.clone();
        std::thread::spawn(move || {
            let seen = await_contended(&common, before);
            drop(restore);
            seen
        })
    };
    let path = fixture
        .manager
        .add_worktree(&mut NoHooks, &beta, &fixture.head)
        .expect("the add passes once its own entry can be made");
    let seen = restorer.join().expect("the restorer");
    assert!(seen > before, "the add failed once before it passed");
    assert!(path.join(".git").is_file(), "and checked the slot out");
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

/// FUB-D5-GENUINE's tree: a tree holding `.git/worktrees/fake-entry/file.txt`,
/// which no checkout may make. Git passes its registry phase, takes the
/// destination over, refuses the path in the checkout, and removes its junk.
fn tree_with_a_git_path(fixture: &Fixture) -> String {
    let blob = git_with_input(&fixture.base, &["hash-object", "-w", "--stdin"], b"x\n");
    let file = git_with_input(
        &fixture.base,
        &["mktree"],
        format!("100644 blob {blob}\tfile.txt\n").as_bytes(),
    );
    let entry = git_with_input(
        &fixture.base,
        &["mktree"],
        format!("040000 tree {file}\tfake-entry\n").as_bytes(),
    );
    let store = git_with_input(
        &fixture.base,
        &["mktree"],
        format!("040000 tree {entry}\tworktrees\n").as_bytes(),
    );
    git_with_input(
        &fixture.base,
        &["mktree"],
        format!("040000 tree {store}\t.git\n100644 blob {blob}\tREADME.md\n").as_bytes(),
    )
}

/// A tree holding one file whose name is 300 bytes, past every supported
/// filesystem's limit on one name: the checkout cannot make it.
fn tree_with_a_name_too_long(fixture: &Fixture) -> String {
    let blob = git_with_input(&fixture.base, &["hash-object", "-w", "--stdin"], b"x\n");
    let long = "n".repeat(300);
    git_with_input(
        &fixture.base,
        &["mktree"],
        format!("100644 blob {blob}\t{long}\n").as_bytes(),
    )
}

/// A commit of `tree` on `fixture.head`, for an add of it.
fn commit_of(fixture: &Fixture, tree: &str) -> String {
    git(
        &fixture.base,
        &["commit-tree", tree, "-p", &fixture.head, "-m", "b329"],
    )
}

/// T15 (record §7.8 and §8.10): an add whose checkout cannot be made fails
/// after Git took its destination over, and Git's junk removal took the
/// destination. Nothing outside Git tells that from another process's prune
/// deleting the add's entry after the takeover (§6.2), so it refuses at once,
/// after one attempt, as a registry refusal carrying Git's message, never as
/// Git state and never attempted again, with nothing left at the slot. That is
/// R14's narrowing (`PR329-A-GENUINE-CHECKOUT-FAILURE-AFTER-THE-TAKEOVER-REFUSES`).
///
/// **"At once" is judged by the add's own waits**
/// (`CI-FLAKE-WINDOWS-ADD-REFUSAL-PAST-REGISTRY-DEADLINE`): no wait of the
/// add's registry accesses slept, and none made an attempt beyond its first; it
/// is not a wall time of the host. The add runs under the production deadline
/// ([`PRODUCTION_REGISTRY_DEADLINE`]). A deadline bounds an access's waits and
/// further attempts, not the runtime of an attempt or of its veto, and `took`
/// times the whole add, with its two Git children: on hosted Windows this add
/// took 3.39 s on 2026-11-20 and 532.4 ms on 2026-11-27, past the test build's
/// 500 ms. Under the production deadline the wall bound on `took` is the
/// deadline the add ran under: a pass rules out a refusal at that deadline, and
/// a red says only that the whole add took that long. Both accesses, the gate's
/// list and the add's own, run on this test's thread, each attempt, veto and
/// wait inline, and every wait goes through [`NoHooks`]'s `registry_pause`,
/// which sleeps on the calling thread, so the thread-local count of slept waits
/// (`super::fixture::slept_pauses`) counts every wait of theirs that slept.
///
/// **A guarantee this test no longer makes**
/// (`CI-FLAKE-WINDOWS-ADD-REFUSAL-PAST-REGISTRY-DEADLINE`): before that finding
/// its wall bound was the test build's 500 ms
/// (`took < REGISTRY_ACCESS_DEADLINE`, on the monotonic clock). A delay in the
/// add that is not a registry wait, and keeps it under ten seconds, now passes.
#[test]
fn an_add_whose_checkout_cannot_be_made_refuses_after_one_attempt_and_leaves_nothing() {
    for (label, kind) in [("git-path", 0_u8), ("name-too-long", 1)] {
        if kind == 1 && !cfg!(unix) {
            continue;
        }
        let fixture = Fixture::created(&format!("registry-genuine-{label}"));
        let _alpha = fixture.add_task(&mut NoHooks, "alpha", 1);
        let tree = if kind == 0 {
            tree_with_a_git_path(&fixture)
        } else {
            tree_with_a_name_too_long(&fixture)
        };
        let commit = commit_of(&fixture, &tree);
        let beta = fixture.task("beta", 1);
        fixture
            .manager
            .write_intent(&mut NoHooks, &beta)
            .expect("the intent");
        let common = fixture.manager.common_git_dir().to_path_buf();
        let _deadline = super::RegistryDeadline::hold(
            fixture.manager.common_git_dir(),
            PRODUCTION_REGISTRY_DEADLINE,
        );
        let before = contended_attempts(&common);
        let slept = super::fixture::slept_pauses();
        let started = std::time::Instant::now();
        let result = fixture.manager.add_worktree(&mut NoHooks, &beta, &commit);
        let took = started.elapsed();
        let message = registry_refusal(result, label);
        assert_eq!(
            contended_attempts(&common),
            before,
            "{label}: one attempt, never attempted again"
        );
        assert_eq!(
            super::fixture::slept_pauses(),
            slept,
            "{label}: no wait of the add slept: {took:?}"
        );
        assert!(
            took < PRODUCTION_REGISTRY_DEADLINE,
            "{label}: refused at once, not at its deadline: {took:?}"
        );
        assert!(
            message.contains("1 attempt(s)") && message.contains("is gone"),
            "{label}: {message}"
        );
        assert!(
            !fixture.manager.slot_path(&beta).exists(),
            "{label}: Git's junk removal took the destination"
        );
    }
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

/// T23 (§7.8): a failure after Git took the destination over is refused, not
/// returned and not attempted again. A prune of the add's entry after the
/// takeover needs a pause inside Git and is executed at the Git level (§6.2,
/// §7.3); the suite reproduces its end state with a required smudge filter that
/// fails its first run only. The add refuses after one attempt, carrying the
/// filter's failure; under option (i) it would be Git state after one attempt,
/// and under option (ii′) Ok after two.
#[cfg(unix)]
#[test]
fn a_failure_after_the_takeover_is_refused_not_returned_and_not_attempted_again() {
    let fixture = Fixture::created("registry-after-takeover");
    let _alpha = fixture.add_task(&mut NoHooks, "alpha", 1);
    let marker = fixture.root.join("b329-filter-ran");
    let script = fixture.root.join("b329-fails-once.sh");
    executable(
        &script,
        &format!(
            "#!/bin/sh\nif [ -e '{}' ]; then exec cat; fi\n: > '{}'\necho 'b329: the smudge \
             filter refuses its first run' >&2\nexit 1\n",
            marker.display(),
            marker.display()
        ),
    );
    require_smudge_filter(&fixture, "b329once", &script);
    let beta = fixture.task("beta", 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &beta)
        .expect("the intent");
    let common = fixture.manager.common_git_dir().to_path_buf();
    let before = contended_attempts(&common);
    let result = fixture
        .manager
        .add_worktree(&mut NoHooks, &beta, &fixture.head);
    let message = registry_refusal(result, "an add whose checkout's filter failed once");
    assert!(marker.exists(), "the filter ran, inside the add's checkout");
    assert_eq!(
        contended_attempts(&common),
        before,
        "one attempt, never attempted again"
    );
    assert!(
        message.contains("1 attempt(s)") && message.contains("b329once"),
        "it carries the filter's failure: {message}"
    );
}

/// T9 at the manager (record §3.4): while R-X is held alone by another thread,
/// as the torn-registration plan holds it, an add refuses within its deadline
/// plus one backoff, with no Git child run and nothing left at its slot, and a
/// list runs at once. The same add succeeds once R-X is released.
#[test]
fn an_add_refuses_within_its_deadline_while_r_x_is_held_alone_and_a_list_does_not_wait() {
    let fixture = Fixture::created("registry-rx-held");
    let beta = fixture.task("beta", 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &beta)
        .expect("the intent");
    let bound = std::time::Duration::from_secs(60);
    let lock = registry_lock_of(fixture.manager.common_git_dir());
    let (held, holding) = std::sync::mpsc::channel::<()>();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let holder = std::thread::spawn(move || {
        let _held = lock
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ = held.send(());
        let _ = released.recv_timeout(bound);
    });
    holding.recv_timeout(bound).expect("R-X held alone");
    let started = std::time::Instant::now();
    let added = fixture
        .manager
        .add_worktree(&mut NoHooks, &beta, &fixture.head);
    let add_took = started.elapsed();
    let started = std::time::Instant::now();
    let listed = fixture.manager.worktree_records();
    let list_took = started.elapsed();
    let _ = release.send(());
    holder.join().expect("the holder");
    let message = registry_refusal(added, "an add while R-X is held alone");
    assert!(message.contains("no attempt ran"), "{message}");
    assert!(
        add_took >= REGISTRY_ACCESS_DEADLINE
            && add_took < REGISTRY_ACCESS_DEADLINE + std::time::Duration::from_secs(5),
        "the add refused at its deadline: {add_took:?}"
    );
    assert!(
        !fixture.manager.slot_path(&beta).exists(),
        "and left no destination it made"
    );
    listed.expect("the list runs beside R-X");
    assert!(
        list_took < REGISTRY_ACCESS_DEADLINE,
        "the list takes no R-X and does not wait: {list_took:?}"
    );
    fixture
        .manager
        .add_worktree(&mut NoHooks, &beta, &fixture.head)
        .expect("the add passes once R-X is released");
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

/// T5's census: no production argv of this module names `prune`. A tripwire
/// over the production region's code lines; the witness above is the
/// behaviour.
#[test]
fn no_production_argv_of_the_manager_names_prune() {
    let source =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/workspace_manager.rs"))
            .expect("this module's source")
            .replace("\r\n", "\n");
    let region = crate::effects::production_region(&source);
    let named: Vec<&str> = region
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .filter(|line| line.contains("\"prune\""))
        .collect();
    assert!(named.is_empty(), "{named:#?}");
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

/// The next line from a linked child that carries `prefix`, within the link's
/// bound; a panic carrying the child's stderr otherwise.
fn line_from(lines: &std::sync::mpsc::Receiver<String>, prefix: &str, stderr: &Path) -> String {
    let deadline = std::time::Instant::now() + super::fixture::LINK_BOUND;
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        match lines.recv_timeout(left) {
            Ok(line) => {
                if let Some(at) = line.find(prefix) {
                    return line[at..].to_owned();
                }
            }
            Err(error) => panic!(
                "no `{prefix}` line from the linked child ({error}); its stderr:\n{}",
                fs::read_to_string(stderr).unwrap_or_default()
            ),
        }
    }
}

/// The `B329_RESULT` line of linked child `number`, read through the
/// `B329_CYCLE` line it says after each of its `cycles` cycles, each within
/// `bound` of the cycle line before it ([`super::fixture::LINK_BOUND`] in T1
/// and T3); a panic carrying the child's stderr otherwise, or when a round
/// arrives out of order or the result before the last round.
///
/// **Why the bound restarts at each cycle** (the record's §9.30, B13). The
/// link's bound only turns a silent peer into a failure, and a child that is
/// still cycling is not silent. Read with [`line_from`], the result's one
/// deadline timed the whole run instead, which is the runner's speed and not
/// the registry's: merge-queue run 37834058719 failed T1 on hosted
/// `windows-latest` at that deadline, with no result line and an empty
/// stderr, and on the persistent Windows guest under load every child was
/// still cycling when the same deadline ended T1 and T3. A child that stops is
/// still caught, `bound` after the last cycle it reported, and the message
/// says how many that was.
fn result_through_cycles(
    lines: &std::sync::mpsc::Receiver<String>,
    number: u32,
    cycles: u32,
    stderr: &Path,
    bound: std::time::Duration,
) -> String {
    let mut reported = 0_u32;
    let mut deadline = std::time::Instant::now() + bound;
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        let line = match lines.recv_timeout(left) {
            Ok(line) => line,
            Err(error) => panic!(
                "no `B329_RESULT` line from the linked child ({error}): process {number} \
                 reported {reported} of its {cycles} cycles and then nothing for {bound:?}; \
                 its stderr:\n{}",
                fs::read_to_string(stderr).unwrap_or_default()
            ),
        };
        if let Some(result) = line.find("B329_RESULT").and_then(|at| line.get(at..)) {
            assert_eq!(
                reported, cycles,
                "process {number} reported its result after {reported} of {cycles} cycles: {result}"
            );
            return result.to_owned();
        }
        if let Some(cycle) = line.find("B329_CYCLE ").and_then(|at| line.get(at..)) {
            reported += 1;
            assert!(
                reported <= cycles && cycle == format!("B329_CYCLE {number} {reported}"),
                "process {number} said `{cycle}` where cycle {reported} of {cycles} was due"
            );
            deadline = std::time::Instant::now() + bound;
        }
    }
}

/// T1 and T3: `processes` coordinators of one repository, each in its own
/// checkout — the first in the main checkout, the others in linked checkouts
/// added with plain Git — each holding its own worktree lock and run lock,
/// run their registry work at once. Each one's R-X is its own; tolerance is
/// what keeps every cycle from failing on another's write in flight. Each
/// child's result is read through its cycle lines
/// ([`result_through_cycles`]), so the link's bound ends a child that stops
/// and never one still cycling, however long its cycles take on the runner.
fn registry_cycles_across(tag: &str, processes: u32, cycles: u32) {
    let fixture = Fixture::created(tag);
    let mut children = Vec::new();
    for number in 0..processes {
        let base = if number == 0 {
            fixture.base.clone()
        } else {
            let linked = fixture.root.join(format!("linked-{number}"));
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
            linked
        };
        let stderr = fixture.root.join(format!("child-{number}.stderr"));
        let number_text = number.to_string();
        let cycles_text = cycles.to_string();
        let (child, lines) = super::fixture::LinkedChild::spawn(
            "workspace_manager::tests::registry_cycles_child",
            &[
                ("B329_BASE", base.as_os_str()),
                ("B329_PRIVATE", fixture.private.as_os_str()),
                ("B329_NUMBER", OsStr::new(&number_text)),
                ("B329_CYCLES", OsStr::new(&cycles_text)),
            ],
            &stderr,
        );
        line_from(&lines, "B329_READY", &stderr);
        children.push((number, child, lines, stderr));
    }
    for (_, child, _, _) in &children {
        assert!(child.send("GO"), "every process is told to start");
    }
    let mut failed = Vec::new();
    for (number, child, lines, stderr) in &children {
        let result =
            result_through_cycles(lines, *number, cycles, stderr, super::fixture::LINK_BOUND);
        loop {
            let line = line_from(lines, "B329_", stderr);
            if line.starts_with("B329_DONE") {
                break;
            }
            failed.push(line);
        }
        let status = child
            .wait_within(super::fixture::LINK_BOUND)
            .unwrap_or_else(|| {
                panic!(
                    "process {number} did not end; its stderr:\n{}",
                    fs::read_to_string(stderr).unwrap_or_default()
                )
            });
        assert!(
            status.success() && result.ends_with("failures=0"),
            "process {number}: {result}, {status:?}; its failures: {failed:#?}"
        );
    }
    assert!(failed.is_empty(), "{failed:#?}");
    assert!(
        processes * cycles >= if cfg!(windows) { 300 } else { 1_000 },
        "the test runs the cycles it claims"
    );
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

/// A [`registry_writer_child`] for `fixture`'s repository, its entry named
/// `name`, once it has said its registration is torn.
fn torn_by_another_process(
    fixture: &Fixture,
    name: &str,
) -> (
    std::sync::Arc<super::fixture::LinkedChild>,
    std::sync::mpsc::Receiver<String>,
    PathBuf,
    PathBuf,
) {
    let admin = fixture
        .manager
        .common_git_dir()
        .join("worktrees")
        .join(name);
    let checkout = fixture.root.join(format!("{name}-checkout"));
    let stderr = fixture.root.join(format!("{name}.stderr"));
    let (child, lines) = super::fixture::LinkedChild::spawn(
        "workspace_manager::tests::registry_writer_child",
        &[
            ("B329_ADMIN", admin.as_os_str()),
            ("B329_CHECKOUT", checkout.as_os_str()),
            ("B329_HEAD", OsStr::new(&fixture.head)),
        ],
        &stderr,
    );
    line_from(&lines, "B329_TORN", &stderr);
    (child, lines, admin, stderr)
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

/// The production registry deadline: `REGISTRY_ACCESS_DEADLINE`'s
/// `#[cfg(not(test))]` value, which a test build cannot name. A test holds it
/// for its repository ([`super::RegistryDeadline`]), as the coordinator's tear
/// witnesses hold `WITNESS_REGISTRY_DEADLINE`, when an access of its must be
/// attempted again before what the test is about can happen: its accesses race
/// real writers, or its own act ends the contention an access meets -- a
/// writer finishing the registration it tore, a remover, a restorer, a wait
/// made through its hooks. Under the test build's 500 ms one attempt the
/// platform makes slow can spend the whole deadline first, and the access
/// refuses with no second attempt (the record's §9.30.10 and §9.31). A test
/// whose tear stays, and whose oracle is the refusal at the deadline, keeps
/// the test build's. A test whose oracle is a refusal at once, and not at the
/// deadline, holds it as well, so that its wall bound is the deadline the
/// access ran under and not the test build's 500 ms, which an add of such a
/// test outlasted on hosted Windows
/// (`CI-FLAKE-WINDOWS-ADD-REFUSAL-PAST-REGISTRY-DEADLINE`).
const PRODUCTION_REGISTRY_DEADLINE: std::time::Duration = std::time::Duration::from_secs(10);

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

/// A manager of the fixture's run under `incarnation`: an earlier or a later
/// coordinator of the same run, over the same repository and private root.
fn of_incarnation(fixture: &Fixture, incarnation: &str) -> WorkspaceManager {
    WorkspaceManager::derive(
        &fixture.base,
        &fixture.private,
        super::fixture::RUN_ID,
        incarnation,
    )
    .expect("derive a manager of the fixture's run under another incarnation")
}

/// Whether `path`, a checkout path Git or the filesystem reported, is an
/// instance of `slot` under `manager`'s execution root: its parent is the
/// slot's namespace directory, and its name is the slot's own component, or
/// that component, `_` and twelve characters of the Crockford alphabet.
///
/// Written here against the names, independently of the parser the manager
/// discovers instances with, so that a parser that stopped recognising an
/// instance cannot also blind this oracle to it.
fn is_instance_of(manager: &WorkspaceManager, slot: &Slot, path: &Path) -> bool {
    const ALPHABET: &str = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    let relative = slot.relative();
    let (Some(namespace), Some(component)) = (
        relative.parent(),
        relative.file_name().and_then(|name| name.to_str()),
    ) else {
        return false;
    };
    let Ok(directory) = canonical_prefix(&manager.execution_root().join(namespace)) else {
        return false;
    };
    let Ok(path) = canonical_prefix(path) else {
        return false;
    };
    if path.parent() != Some(directory.as_path()) {
        return false;
    }
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    name == component
        || name
            .strip_prefix(component)
            .and_then(|rest| rest.strip_prefix('_'))
            .is_some_and(|tag| tag.len() == 12 && tag.chars().all(|c| ALPHABET.contains(c)))
}

/// Every registration Git lists whose checkout is an instance of `slot`.
fn registered_instances_of(manager: &WorkspaceManager, slot: &Slot) -> Vec<PathBuf> {
    manager
        .worktree_records()
        .expect("Git enumerates the store")
        .into_iter()
        .map(WorktreeRecord::into_path)
        .filter(|path| is_instance_of(manager, slot, path))
        .collect()
}

/// Every entry under `slot`'s namespace directory that is an instance of it.
fn instance_directories_of(manager: &WorkspaceManager, slot: &Slot) -> Vec<PathBuf> {
    let relative = slot.relative();
    let namespace = relative.parent().expect("a slot path has a namespace");
    match fs::read_dir(manager.execution_root().join(namespace)) {
        Ok(entries) => entries
            .map(|entry| entry.expect("a namespace entry").path())
            .filter(|path| is_instance_of(manager, slot, path))
            .collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => panic!("list {}: {error}", namespace.display()),
    }
}

/// What a dead incarnation's Git writer that had not yet run does once it
/// runs: `git worktree add --detach` at `path`, which makes the leading
/// directories, the checkout and the registration and writes no intent.
fn late_add(fixture: &Fixture, path: &Path) {
    git_os(
        &fixture.base,
        &[
            OsStr::new("worktree"),
            OsStr::new("add"),
            OsStr::new("-q"),
            OsStr::new("--detach"),
            path.as_os_str(),
            OsStr::new(&fixture.head),
        ],
    );
}

/// The removal and intent removal every walk makes of a slot, in the frozen
/// walks' order (`finalize.rs`'s `scrub_slots`, `recover.rs`'s reclaims).
fn reclaim_slot(manager: &WorkspaceManager, slot: &Slot) -> Result<(), UpstrokeError> {
    manager.remove_worktree(&mut NoHooks, slot)?;
    manager.remove_intent(&mut NoHooks, slot)
}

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

/// The follow-up C record's §6.11: a registration of the repository's store
/// whose `gitdir` cannot be read — a directory stands where the file should
/// be — at `<common git dir>/worktrees/<name>`. Git's own list passes over it;
/// the read that discovers earlier incarnations' instances and the removal's
/// scan fail on it, on every attempt, until it is gone.
fn plant_an_unreadable_registration(common_git_dir: &Path, name: &str) -> PathBuf {
    let admin = common_git_dir.join("worktrees").join(name);
    create_dir(&admin.join("gitdir"));
    write_file(&admin.join("commondir"), b"../..\n");
    admin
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

/// T-FIN1 (§5.4): an earlier incarnation's writer adds its instance after
/// finalization's task scrub. The final sweep at the root's removal finds it
/// — directory and registration — removes it through its kind's removal, and
/// the root is removed.
#[test]
fn the_final_sweep_removes_an_instance_an_earlier_incarnation_added_after_the_scrub() {
    let fixture = Fixture::created("final-sweep");
    let earlier = of_incarnation(&fixture, "inc-0");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    for slot in fixture.manager.intents().expect("intents") {
        fixture
            .manager
            .remove_worktree_proving(&mut NoHooks, &slot, WriterProof::NoWriterAlive)
            .expect("the task scrub");
        fixture
            .manager
            .remove_intent(&mut NoHooks, &slot)
            .expect("the task scrub's intent removal");
    }
    let late = earlier.slot_path(&slot);
    late_add(&fixture, &late);
    let late_admin = super::fixture::registration_of(&fixture.manager, &late);

    let (mut hooks, shared) = harness();
    let removed = fixture
        .manager
        .remove_execution_root(&mut hooks)
        .expect("finalization's last step");
    assert!(removed, "the sweep left the root empty, and it was removed");
    assert!(!late.exists() && !late_admin.exists());
    assert!(registered_instances_of(&fixture.manager, &slot).is_empty());
    let harness = shared.lock().expect("the harness");
    assert_eq!(
        harness.count(
            EffectSiteId::Worktree(WorktreeSite::Remove),
            HookPhase::After
        ),
        1,
        "the instance went through its kind's removal site, once"
    );
    assert_eq!(
        harness.count(
            EffectSiteId::Worktree(WorktreeSite::RemoveExecutionRoot),
            HookPhase::After
        ),
        1
    );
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

/// One frozen scrub step, `finalize.rs`'s private `scrub_slots`, through the
/// manager's public calls: for every slot `intents()` returns that the step
/// keeps, the forced removal under the finalizer's proof, then the intent.
/// `scrub_slots` is frozen, so this sequence cannot drift from it; what it
/// returns is the count the frozen step returns.
fn scrub_kind(
    manager: &WorkspaceManager,
    hooks: &mut dyn EffectHooks,
    keep: fn(&Slot) -> bool,
) -> Result<usize, UpstrokeError> {
    let mut count = 0;
    for slot in manager.intents()? {
        if !keep(&slot) {
            continue;
        }
        let passed_over =
            manager.remove_worktree_proving(hooks, &slot, WriterProof::NoWriterAlive)?;
        assert!(
            passed_over.is_empty(),
            "no registration here names nothing: {passed_over:?}"
        );
        manager.remove_intent(hooks, &slot)?;
        count += 1;
    }
    Ok(count)
}

fn tasks_only(slot: &Slot) -> bool {
    matches!(slot, Slot::Task { .. })
}

fn snapshots_only(slot: &Slot) -> bool {
    matches!(slot, Slot::Snapshot { .. })
}

/// One instance an oracle tracks: its checkout, its registration's
/// administrative directory, captured by `gitdir` before anything ran, and
/// its intent.
struct Tracked {
    checkout: PathBuf,
    admin: PathBuf,
    intent: PathBuf,
}

/// The instance `manager` adds of `slot`, intent first, tracked.
fn add_tracked(fixture: &Fixture, manager: &WorkspaceManager, slot: &Slot) -> Tracked {
    manager
        .write_intent(&mut NoHooks, slot)
        .expect("write the intent");
    let checkout = manager
        .add_worktree(&mut NoHooks, slot, &fixture.head)
        .expect("add the worktree");
    Tracked {
        admin: super::fixture::registration_of(&fixture.manager, &checkout),
        intent: manager.intent_path(slot),
        checkout,
    }
}

/// The frozen `CrossKind` fixture (`finalize.rs:370-400`) and, with
/// `earlier`, the replacement's second fixture: alpha's task `g1`, the
/// integration snapshot of sequence 1 torn as a killed add leaves it, and an
/// earlier incarnation's instance of alpha beside the fixture's own.
struct CrossKindInstances {
    alpha: Slot,
    snapshot: Slot,
    tracked: Vec<Tracked>,
}

impl CrossKindInstances {
    fn build(fixture: &Fixture, earlier: bool) -> Self {
        let alpha = fixture.task("alpha", 1);
        let mut tracked = vec![add_tracked(fixture, &fixture.manager, &alpha)];
        if earlier {
            let earlier = of_incarnation(fixture, "inc-0");
            tracked.push(add_tracked(fixture, &earlier, &alpha));
        }
        let snapshot = Slot::Snapshot {
            name: SnapshotName::integration(1),
        };
        let mut torn = add_tracked(fixture, &fixture.manager, &snapshot);
        torn.admin = tear_registration(&fixture.manager, &torn.checkout);
        assert_enumeration_dies_on(fixture, &torn.admin);
        tracked.push(torn);
        assert_eq!(
            fixture.manager.intents().expect("intents"),
            vec![alpha.clone(), snapshot.clone()],
            "one task slot and one snapshot slot, whatever instances each has"
        );
        Self {
            alpha,
            snapshot,
            tracked,
        }
    }

    /// R-O1's assertion, which asks Git and not a suffix: no registration
    /// names any instance of either slot, every captured administrative path
    /// is absent, and every checkout and intent is gone.
    fn assert_converged(&self, fixture: &Fixture) {
        assert!(
            fixture.manager.intents().expect("intents").is_empty(),
            "both slots are reclaimed"
        );
        for tracked in &self.tracked {
            assert!(
                !tracked.checkout.exists() && !tracked.admin.exists() && !tracked.intent.exists(),
                "{} is reclaimed, its registration and intent with it",
                tracked.checkout.display()
            );
        }
        for slot in [&self.alpha, &self.snapshot] {
            assert!(
                registered_instances_of(&fixture.manager, slot).is_empty(),
                "Git lists no instance of {slot:?}"
            );
        }
    }
}

/// Answers `Error` at the `stop`-th phase it sees, and records every phase.
struct StopAt {
    stop: usize,
    seen: Vec<(EffectSiteId, HookPhase)>,
}

impl EffectHooks for StopAt {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        self.seen.push((site, phase));
        if self.seen.len() == self.stop {
            Injection::Error
        } else {
            Injection::Proceed
        }
    }

    fn refusal_cause(&self) -> Option<String> {
        None
    }
}

/// R-O2, the replacement for `finalize.rs:421-422` at every injected phase
/// (`a_cross_kind_scrub_stopped_at_any_phase_converges_on_the_next`): both
/// scrubs stopped at the stop-th phase, then both again without injection,
/// R-O1's assertion after every retry, and a completed run's phases exactly
/// the frozen test's ten — on the frozen fixture or, with `earlier`, on its
/// second-incarnation twin. The two `r_o2_*` tests in `staging_and_scrub` run one fixture each and
/// hold both to the same ten, so an earlier incarnation's instance costs no
/// phase of its own.
fn stop_a_cross_kind_scrub_at_every_phase(earlier: bool) {
    let mut stop = 0;
    let completed = loop {
        stop += 1;
        assert!(
            stop <= 32,
            "two scrubs of one slot each consult a bounded number of phases"
        );
        let fixture = Fixture::created(&format!("r-o2-{earlier}-{stop}"));
        let instances = CrossKindInstances::build(&fixture, earlier);
        let mut hooks = StopAt {
            stop,
            seen: Vec::new(),
        };
        let stopped = scrub_kind(&fixture.manager, &mut hooks, tasks_only)
            .and_then(|_| scrub_kind(&fixture.manager, &mut hooks, snapshots_only));
        for tracked in &instances.tracked {
            if tracked.checkout.exists() || tracked.admin.exists() {
                assert!(
                    tracked.intent.exists(),
                    "stopped at phase {stop}: {} outlives its intent",
                    tracked.checkout.display()
                );
            }
        }
        scrub_kind(&fixture.manager, &mut NoHooks, tasks_only)
            .and_then(|_| scrub_kind(&fixture.manager, &mut NoHooks, snapshots_only))
            .unwrap_or_else(|error| {
                panic!("stopped at phase {stop}, the next scrubs converge: {error}")
            });
        instances.assert_converged(&fixture);
        if stopped.is_ok() {
            break hooks.seen;
        }
    };
    let remove = EffectSiteId::Worktree(WorktreeSite::Remove);
    let remove_intent = EffectSiteId::Worktree(WorktreeSite::RemoveIntent);
    let snapshot_remove = EffectSiteId::Snapshot(SnapshotSite::Remove);
    let snapshot_remove_intent = EffectSiteId::Snapshot(SnapshotSite::RemoveIntent);
    assert_eq!(
        completed,
        vec![
            (remove, HookPhase::Before),
            (remove, HookPhase::After),
            (snapshot_remove, HookPhase::Before),
            (snapshot_remove, HookPhase::After),
            (remove_intent, HookPhase::Before),
            (remove_intent, HookPhase::After),
            (snapshot_remove, HookPhase::Before),
            (snapshot_remove, HookPhase::After),
            (snapshot_remove_intent, HookPhase::Before),
            (snapshot_remove_intent, HookPhase::After),
        ],
        "the frozen test's ten phases, with {} instance(s) of alpha",
        if earlier { 2 } else { 1 }
    );
}

/// What a census of the execution root finds: every entry under the three
/// slot namespaces, and every checkout under the root Git lists, each as
/// `<namespace>/<name>`, and every file in its intents directory, by name.
///
/// The intents are a census half of their own because an intent is an
/// instance's durable record too: a resume that removed every earlier
/// instance's checkout and registration and kept their intents left the
/// first two halves clean (the follow-up C record, §6.10).
fn instance_census(manager: &WorkspaceManager) -> (Vec<String>, Vec<String>, Vec<String>) {
    let root = canonical_prefix(manager.execution_root()).expect("the root's canonical prefix");
    let mut entries = Vec::new();
    for namespace in ["tasks", "merge", "snapshots"] {
        if let Ok(listing) = fs::read_dir(root.join(namespace)) {
            for entry in listing {
                let entry = entry.expect("a namespace entry");
                entries.push(format!(
                    "{namespace}/{}",
                    entry.file_name().to_string_lossy()
                ));
            }
        }
    }
    let mut registered = Vec::new();
    for record in manager
        .worktree_records()
        .expect("Git enumerates the store")
    {
        let path = canonical_prefix(record.path()).expect("a registered path's prefix");
        if let Ok(relative) = path.strip_prefix(&root) {
            registered.push(relative.to_string_lossy().replace('\\', "/"));
        }
    }
    let intents = intent_names(manager);
    entries.sort();
    registered.sort();
    (entries, registered, intents)
}

/// Every file name in `manager`'s intents directory, sorted; none when the
/// directory does not exist.
fn intent_names(manager: &WorkspaceManager) -> Vec<String> {
    let directory = manager.execution_root().join("intents");
    let mut names = match fs::read_dir(&directory) {
        Ok(listing) => listing
            .map(|entry| {
                entry
                    .expect("an intents entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect::<Vec<_>>(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => panic!("list {}: {error}", directory.display()),
    };
    names.sort();
    names
}

/// The three halves of [`instance_census`] hold only `manager`'s own
/// instances: each entry and registration ends in `_<tag>`, and each intent
/// in `_<tag>.intent`.
fn assert_only_own_instances(manager: &WorkspaceManager, when: &str) {
    let suffix = format!("_{}", manager.instance_tag().as_str());
    let intent_suffix = format!("{suffix}.intent");
    let (entries, registered, intents) = instance_census(manager);
    for (name, own) in entries
        .iter()
        .chain(&registered)
        .map(|name| (name, &suffix))
        .chain(intents.iter().map(|name| (name, &intent_suffix)))
    {
        assert!(
            name.ends_with(own.as_str()),
            "{when}: `{name}` is not this incarnation's instance; census {entries:?} / \
             {registered:?} / {intents:?}"
        );
    }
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
            .remove_execution_root(&mut NoHooks)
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

/// Whether `manager`'s own instance of `slot` is registered with Git and
/// checked out at `base`.
fn healthy_instance(manager: &WorkspaceManager, slot: &Slot, base: &str) -> bool {
    let checkout = manager.slot_path(slot);
    manager
        .worktree_records()
        .expect("Git enumerates the store")
        .into_iter()
        .any(|record| crate::util::same_path(record.path(), &checkout))
        && git(&checkout, &["rev-parse", "HEAD"]) == base
}

/// A rerere resolution the user recorded the ordinary way (§5.2's witness,
/// as a fixture): `r.txt` of ten lines whose fifth is `main` on `main` and
/// `side` on a side commit; the user's own pick of the side commit
/// conflicted, they wrote the fifth line as `resolved`, ran `git rerere` and
/// aborted. The repository then enables rerere and its auto-update, so a
/// pick that reached rerere would replay the resolution and stage it.
struct RecordedResolution {
    main: String,
    side: String,
    rr_cache: PathBuf,
}

fn record_a_resolution(fixture: &Fixture) -> RecordedResolution {
    let base = &fixture.base;
    let lines = |fifth: &str| -> String {
        (1..=10)
            .map(|line| format!("line {line} {}\n", if line == 5 { fifth } else { "base" }))
            .collect()
    };
    write_file(&base.join("r.txt"), lines("base").as_bytes());
    git(base, &["add", "r.txt"]);
    git(base, &["commit", "-q", "-m", "rerere base"]);
    git(base, &["checkout", "-q", "-b", "rerere-side"]);
    write_file(&base.join("r.txt"), lines("side").as_bytes());
    git(base, &["commit", "-q", "-am", "rerere side"]);
    let side = git(base, &["rev-parse", "HEAD"]);
    git(base, &["checkout", "-q", "main"]);
    write_file(&base.join("r.txt"), lines("main").as_bytes());
    git(base, &["commit", "-q", "-am", "rerere main"]);
    let main = git(base, &["rev-parse", "HEAD"]);
    let pick = git_out(base, &["-c", "rerere.enabled=true", "cherry-pick", &side]);
    assert!(!pick.status.success(), "the user's own pick conflicts");
    write_file(&base.join("r.txt"), lines("resolved").as_bytes());
    git(base, &["-c", "rerere.enabled=true", "rerere"]);
    git(base, &["cherry-pick", "--abort"]);
    git(base, &["config", "rerere.enabled", "true"]);
    git(base, &["config", "rerere.autoUpdate", "true"]);
    let rr_cache = fixture.manager.common_git_dir().join("rr-cache");
    assert!(
        !tree_bytes(&rr_cache).is_empty(),
        "the premise: the user's resolution is recorded in the shared rr-cache"
    );
    RecordedResolution {
        main,
        side,
        rr_cache,
    }
}

/// The slot's own git dir (its registration), for its `MERGE_RR`.
fn slot_git_dir(fixture: &Fixture, slot: &Slot) -> PathBuf {
    super::fixture::registration_of(&fixture.manager, &fixture.manager.slot_path(slot))
}

/// The running Git's version as `(major, minor)`.
fn git_version() -> (u32, u32) {
    let text = git(Path::new("."), &["version"]);
    let numbers = text
        .trim_start_matches("git version ")
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|part| part.parse::<u32>().ok())
        .collect::<Vec<_>>();
    match numbers.as_slice() {
        [major, minor, ..] => (*major, *minor),
        _ => panic!("an unreadable `git version`: {text}"),
    }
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

/// How long a witness waits for anything it handshakes on, and how long a
/// held filter or helper waits for its release before it gives up: so a
/// mutation that breaks a handshake fails its test rather than wedging it.
#[cfg(unix)]
const WITNESS_BOUND: std::time::Duration = std::time::Duration::from_secs(60);

/// Wait, within [`WITNESS_BOUND`], for `marker` to exist.
#[cfg(unix)]
fn await_marker(marker: &Path, what: &str) {
    let deadline = std::time::Instant::now() + WITNESS_BOUND;
    while !marker.exists() {
        assert!(
            std::time::Instant::now() < deadline,
            "{what} did not happen within {WITNESS_BOUND:?}"
        );
        super::fixture::rest(std::time::Duration::from_millis(10));
    }
}

/// `path` as one POSIX shell word: single-quoted, with each `'` in it
/// closed, escaped and reopened (`'\''`). Git hands a filter's command to the
/// shell, and the witnesses' scripts assign their directory in shell, so a
/// temporary directory whose name holds a space or an apostrophe reaches both
/// whole (the follow-up C record, §6.10).
#[cfg(unix)]
fn sh_quoted(path: &Path) -> String {
    let text = path.to_str().expect("a fixture path is UTF-8");
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// The DESC witness's repository (the record, §3.3.3): `.gitattributes`
/// sends `*.dat` through the `hold` filter, whose smudge runs `script`; C1
/// adds `b.dat`, and C2, on top of it, rewrites `a.txt` as `C2 base`. Returns
/// `(c1, c2)`.
#[cfg(unix)]
fn filtered_commits(fixture: &Fixture, script: &Path) -> (String, String) {
    let base = &fixture.base;
    git(
        base,
        &[
            "config",
            "filter.hold.smudge",
            &format!("sh {}", sh_quoted(script)),
        ],
    );
    git(base, &["config", "filter.hold.clean", "cat"]);
    write_file(&base.join(".gitattributes"), b"*.dat filter=hold\n");
    write_file(&base.join("b.dat"), b"held data\n");
    git(base, &["add", ".gitattributes", "b.dat"]);
    git(base, &["commit", "-q", "-m", "C1"]);
    let c1 = git(base, &["rev-parse", "HEAD"]);
    write_file(&base.join("a.txt"), b"C2 base\n");
    git(base, &["commit", "-q", "-am", "C2"]);
    let c2 = git(base, &["rev-parse", "HEAD"]);
    (c1, c2)
}

/// The successor's half of every route: its walk reclaims the slot — every
/// instance and intent the dead incarnation left — it adds its own instance
/// at C2, and the worker writes its paid edits there. Returns the successor's
/// checkout.
#[cfg(unix)]
fn successor_takes_the_slot(successor: &WorkspaceManager, slot: &Slot, c2: &str) -> PathBuf {
    for found in successor.intents().expect("intents") {
        reclaim_slot(successor, &found).expect("the successor's walk");
    }
    successor
        .write_intent(&mut NoHooks, slot)
        .expect("the successor's intent");
    let checkout = successor
        .add_worktree(&mut NoHooks, slot, c2)
        .expect("the successor's instance");
    write_file(&checkout.join("a.txt"), b"paid worker edits\n");
    checkout
}

/// What every route asserts at the end: the successor's checkout holds the
/// paid edits, its registration is there and names it, and its HEAD is C2.
#[cfg(unix)]
fn assert_successor_intact(successor: &WorkspaceManager, checkout: &Path, c2: &str) {
    assert_eq!(
        fs::read_to_string(checkout.join("a.txt")).ok().as_deref(),
        Some("paid worker edits\n"),
        "PAID EDITS LOST: the dead incarnation's writer reached the successor's checkout"
    );
    let admin = successor
        .revalidate_removal_proving(checkout, WriterProof::Unknown)
        .expect("the store binds")
        .admin;
    assert!(
        admin.is_some_and(|admin| admin.is_dir()),
        "REGISTRATION LOST: the successor's checkout is no longer registered"
    );
    assert_eq!(git(checkout, &["rev-parse", "HEAD"]), c2, "HEAD REWRITTEN");
}

/// The DESC witness's **filter** route through the production funnels
/// (the record, §3.3.3; at base, #329's `witness-locks-filter-base.log`): a
/// dead incarnation's add is held in its checkout's smudge filter; the
/// successor reclaims the slot, adds its own and writes the paid edits; the
/// filter is released, the dead add's checkout fails, and its junk removal
/// deletes its own paths by name. Under one name per slot that is the
/// successor's registration and checkout; under per-incarnation instances it
/// is the dead incarnation's own, already gone.
#[cfg(unix)]
#[test]
fn desc_filter_route_a_dead_adds_junk_removal_cannot_reach_the_successors_slot() {
    let fixture = Fixture::created("desc-filter-route");
    let hold = fixture.root.join("hold");
    create_dir(&hold);
    let script = hold.join("filter.sh");
    write_file(
        &script,
        format!(
            "dir={dir}\n\
             if mkdir \"$dir/claimed\" 2>/dev/null; then\n\
             : > \"$dir/held\"\n\
             n=0\n\
             while [ ! -e \"$dir/release\" ] && [ \"$n\" -lt 6000 ]; do sleep 0.01; n=$((n+1)); done\n\
             fi\n\
             exec cat\n",
            dir = sh_quoted(&hold)
        )
        .as_bytes(),
    );
    let (c1, c2) = filtered_commits(&fixture, &script);
    let slot = fixture.task("alpha", 1);
    let dead = of_incarnation(&fixture, "inc-0");
    dead.write_intent(&mut NoHooks, &slot)
        .expect("the dead incarnation's intent");
    let dead_add = {
        let (dead, slot) = (dead.clone(), slot.clone());
        std::thread::spawn(move || dead.add_worktree(&mut NoHooks, &slot, &c1))
    };
    await_marker(
        &hold.join("held"),
        "the dead add's checkout reaching its filter",
    );

    let checkout = successor_takes_the_slot(&fixture.manager, &slot, &c2);
    write_file(&hold.join("release"), b"");
    let dead_outcome = dead_add.join().expect("the dead add's thread");
    assert!(
        dead_outcome.is_err(),
        "the dead add's checkout lost its directory and failed: {dead_outcome:?}"
    );
    assert_successor_intact(&fixture.manager, &checkout, &c2);
}

/// The DESC witness's **helper** route (the record, §3.3.3; #329's
/// `pr329-d3-reg-recreated` result): the dead add completes, but its filter
/// started a helper that keeps the checkout's path and, once released, runs
/// `git -C <that path> reset --hard HEAD` after the successor has re-taken
/// the slot. Under one name per slot it resets the successor's checkout and
/// the paid edits are lost; under per-incarnation instances the path it kept
/// is the dead incarnation's own, which the successor's walk removed.
#[cfg(unix)]
#[test]
fn desc_helper_route_a_dead_filters_late_helper_cannot_reach_the_successors_slot() {
    let fixture = Fixture::created("desc-helper-route");
    let hold = fixture.root.join("hold");
    create_dir(&hold);
    let script = hold.join("filter.sh");
    write_file(
        &script,
        format!(
            "dir={dir}\n\
             if mkdir \"$dir/claimed\" 2>/dev/null; then\n\
             top=\"$(pwd)\"\n\
             ( unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR\n\
               n=0\n\
               while [ ! -e \"$dir/release\" ] && [ \"$n\" -lt 6000 ]; do sleep 0.01; n=$((n+1)); done\n\
               git -C \"$top\" reset -q --hard HEAD > \"$dir/helper.log\" 2>&1\n\
               : > \"$dir/helper-done\" ) < /dev/null > /dev/null 2>&1 &\n\
             fi\n\
             exec cat\n",
            dir = sh_quoted(&hold)
        )
        .as_bytes(),
    );
    let (c1, c2) = filtered_commits(&fixture, &script);
    let slot = fixture.task("alpha", 1);
    let dead = of_incarnation(&fixture, "inc-0");
    dead.write_intent(&mut NoHooks, &slot)
        .expect("the dead incarnation's intent");
    dead.add_worktree(&mut NoHooks, &slot, &c1)
        .expect("the dead add completes; its filter's helper lives on");
    assert!(
        hold.join("claimed").is_dir(),
        "the filter started its helper"
    );

    let checkout = successor_takes_the_slot(&fixture.manager, &slot, &c2);
    write_file(&hold.join("release"), b"");
    await_marker(&hold.join("helper-done"), "the helper's late reset");
    assert_successor_intact(&fixture.manager, &checkout, &c2);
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

const INSTANCE_KILL_ROOT: &str = "UPSTROKE_PR330_INSTANCE_KILL_ROOT";
const INSTANCE_KILL_INCARNATION: &str = "UPSTROKE_PR330_INSTANCE_KILL_INCARNATION";
const INSTANCE_KILL_PHASE: &str = "UPSTROKE_PR330_INSTANCE_KILL_PHASE";
const INSTANCE_KILL_SLOT: &str = "UPSTROKE_PR330_INSTANCE_KILL_SLOT";

/// The real `git` on this process's `PATH`, which P-3's stub hands on to.
#[cfg(unix)]
fn real_git() -> PathBuf {
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
        .map(|directory| directory.join("git"))
        .find(|candidate| candidate.is_file())
        .expect("a git on PATH")
}

#[cfg(unix)]
const LATE_ADD_ROOT: &str = "UPSTROKE_PR330_LATE_ADD_ROOT";
#[cfg(unix)]
const LATE_ADD_HOLD: &str = "UPSTROKE_PR330_LATE_ADD_HOLD";
#[cfg(unix)]
const LATE_ADD_REAL_GIT: &str = "UPSTROKE_PR330_LATE_ADD_REAL_GIT";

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

/// Acts once at `phase` of `site`, then proceeds.
struct AtPhase<F: FnMut()> {
    site: EffectSiteId,
    phase: HookPhase,
    act: Option<F>,
}

impl<F: FnMut()> AtPhase<F> {
    fn new(site: EffectSiteId, phase: HookPhase, act: F) -> Self {
        Self {
            site,
            phase,
            act: Some(act),
        }
    }
}

impl<F: FnMut()> EffectHooks for AtPhase<F> {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        if site == self.site && phase == self.phase {
            if let Some(mut act) = self.act.take() {
                act();
            }
        }
        Injection::Proceed
    }

    fn refusal_cause(&self) -> Option<String> {
        None
    }
}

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

/// Collect each case's outcome before asserting, so that a red run reports
/// every case's answer and not only the first.
fn report_cases(cases: &[(String, Result<(), String>)]) {
    let failed: Vec<String> = cases
        .iter()
        .filter_map(|(label, outcome)| outcome.as_ref().err().map(|why| format!("{label}: {why}")))
        .collect();
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// The registry refusal a case expects, naming `words`, or why not.
fn refused_naming<T: std::fmt::Debug>(
    result: Result<T, UpstrokeError>,
    words: &[&str],
) -> Result<(), String> {
    match result {
        Err(UpstrokeError::RegistryRefused { message }) => {
            match words.iter().find(|word| !message.contains(**word)) {
                None => Ok(()),
                Some(word) => Err(format!("a registry refusal not naming `{word}`: {message}")),
            }
        }
        other => Err(format!("expected a registry refusal, got {other:?}")),
    }
}

/// T-C1-CLS-MGR's construction, W-CLS-GIT's (the design's executed E4
/// `md_empty_head`) at the manager: the candidate changes `a.txt` on `seed`, the
/// integration head is a commit of the empty tree on `seed`, the staging slot is
/// added at the head and the proposal pick stops on a modify/delete conflict.
/// Returns the staging slot, its checkout, its registration entry and the head.
fn a_conflicted_staging_pick_on_an_empty_head(
    fixture: &Fixture,
) -> (Slot, PathBuf, PathBuf, String) {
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
    (staging, checkout, entry, head)
}

/// T-C1-CLS-MGR (FUF-R1-1): with the staging entry's `index` deleted after the
/// pick, Git reads an empty index, and the modify/delete conflict on an empty
/// head reads as the empty pick. At C the classification answers
/// `Ok(ProposalState::Empty)`; under F it is a registry refusal naming the
/// staging checkout and `index`, and the classification wrote no index.
#[test]
fn a_staging_conflict_read_through_a_deleted_index_is_refused_not_classified_as_an_empty_pick() {
    let fixture = Fixture::created("f-cls-index");
    let (staging, checkout, entry, head) = a_conflicted_staging_pick_on_an_empty_head(&fixture);
    fs::remove_file(entry.join("index")).expect("a prune deletes the staging entry's index");
    let outcome = refused_naming(
        fixture.manager.proposal_state(&staging, &head),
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
    let (staging, _, entry, head) = a_conflicted_staging_pick_on_an_empty_head(&fixture);
    fs::remove_file(entry.join("gitdir")).expect("a prune deletes the staging entry's gitdir");
    let outcome = refused_naming(fixture.manager.proposal_state(&staging, &head), &["gitdir"]);
    report_cases(&[("gitdir deleted after the pick".to_owned(), outcome)]);
}

/// T-C1-CLS-MGR, `HEAD` deleted: the classification's first read fails, which
/// at C is a Git error and under F a registry refusal naming `HEAD`.
#[test]
fn a_staging_classification_whose_head_is_deleted_is_a_registry_refusal_not_a_git_error() {
    let fixture = Fixture::created("f-cls-head");
    let (staging, _, entry, head) = a_conflicted_staging_pick_on_an_empty_head(&fixture);
    fs::remove_file(entry.join("HEAD")).expect("a prune deletes the staging entry's HEAD");
    let outcome = refused_naming(fixture.manager.proposal_state(&staging, &head), &["HEAD"]);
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

/// A task slot added at `at`, with its checkout and registration entry.
fn task_slot_at(fixture: &Fixture, key: &str, at: &str) -> (Slot, PathBuf, PathBuf) {
    let slot = fixture.task(key, 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &slot)
        .expect("the intent");
    let checkout = fixture
        .manager
        .add_worktree(&mut NoHooks, &slot, at)
        .expect("the worktree");
    let entry = super::fixture::registration_of(&fixture.manager, &checkout);
    (slot, checkout, entry)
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

/// A repair slot left conflicted on `a.txt` by its materialization, with its
/// checkout and registration entry.
fn a_conflicted_repair_slot(fixture: &Fixture) -> (Slot, PathBuf, PathBuf) {
    let ours = commit_changing_a(fixture, &fixture.seed, "ours\n", "ours");
    let theirs = commit_changing_a(fixture, &fixture.seed, "theirs\n", "theirs");
    let (slot, checkout, entry) = task_slot_at(fixture, "alpha", &ours);
    assert_eq!(
        fixture
            .manager
            .repair_materialize(&mut NoHooks, &slot, &theirs)
            .expect("the conflict a repair materializes through"),
        Materialized::Conflict
    );
    (slot, checkout, entry)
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

/// The scratch root of a [`linked_registry_guarded_reads_child`], given to it
/// alone.
#[cfg(unix)]
const F_LINKED_ROOT: &str = "UPSTROKE_TEST_F_LINKED_ROOT";

/// Where the managed base sits below that root.
#[cfg(unix)]
const F_LINKED_BASE: &str = "UPSTROKE_TEST_F_LINKED_BASE";

/// Which sequence the child runs: `C4`, `C5`, or `C4 with nothing inherited`.
#[cfg(unix)]
const F_LINKED_SEQUENCE: &str = "UPSTROKE_TEST_F_LINKED_SEQUENCE";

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
    let sequence = sequence.to_string_lossy().into_owned();
    let root = PathBuf::from(std::env::var_os(F_LINKED_ROOT).expect("the scratch root"));
    let below = PathBuf::from(std::env::var_os(F_LINKED_BASE).expect("the base below the root"));
    let base = root.join(&below);
    let head = git(&base, &["rev-parse", "HEAD"]);
    let manager = WorkspaceManager::derive(
        &base,
        &root.join("private"),
        super::fixture::RUN_ID,
        "inc-linked",
    )
    .unwrap_or_else(|error| panic!("{sequence}: derive: {error}"));
    if sequence == "C4 with nothing inherited" {
        super::fixture::link_directory(
            &root.join("other").join(".git").join("worktrees"),
            &base.join(".git").join("worktrees"),
        );
    }
    assert_eq!(
        manager.common_git_dir(),
        fs::canonicalize(base.join(".git"))
            .expect("the run's common directory")
            .as_path(),
        "{sequence}: the run's common directory is the base's own"
    );
    manager
        .create_execution_root(&mut NoHooks)
        .expect("the execution root");
    let slot = Slot::Task {
        key: "linked".to_owned(),
        generation: 1,
    };
    manager
        .write_intent(&mut NoHooks, &slot)
        .expect("the slot's intent");
    let path = manager
        .add_worktree(&mut NoHooks, &slot, &head)
        .unwrap_or_else(|error| panic!("{sequence}: the slot add: {error}"));
    let pointer = fs::read_to_string(path.join(".git")).expect("the slot's .git");
    let entry = fs::canonicalize(
        pointer
            .trim()
            .strip_prefix("gitdir:")
            .expect("a gitdir pointer")
            .trim(),
    )
    .expect("the slot's registration entry");
    assert!(
        entry.starts_with(
            fs::canonicalize(root.join("other").join(".git").join("worktrees"))
                .expect("the other repository's store")
        ),
        "{sequence}: the slot's registration is in the linked store: {}",
        entry.display()
    );
    write_file(&path.join("worker.txt"), b"a file the worker made\n");
    let staged = manager.candidate_stage(&mut NoHooks, &slot, &[]);
    if sequence == "C4 with nothing inherited" {
        match staged {
            Err(UpstrokeError::RegistryRefused { message })
                if message.contains("which is not this repository's common git dir") => {}
            other => panic!(
                "{sequence}: with nothing inherited the guarded read refuses by the original \
                 rule: {other:?}"
            ),
        }
        return;
    }
    staged.unwrap_or_else(|error| panic!("{sequence}: the capture stages: {error}"));
    let captured = manager
        .candidate_write_tree(&mut NoHooks, &slot)
        .unwrap_or_else(|error| panic!("{sequence}: the capture writes its tree: {error}"));
    assert_eq!(
        git(&base, &["ls-tree", "--name-only", &captured]),
        "a.txt\nworker.txt",
        "{sequence}: the capture holds the slot's work"
    );
    let kept = manager
        .kept_instances(&mut NoHooks, &slot)
        .unwrap_or_else(|error| panic!("{sequence}: the kept-instance read: {error}"));
    assert!(
        kept.is_empty(),
        "{sequence}: the populated slot's registration reads whole: {kept:?}"
    );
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

/// `target`, which [`link_store_to`] moved the store to, as a manager derived
/// over the link pins it: canonical, with no verbatim prefix.
fn pinned_target(target: &Path) -> PathBuf {
    strip_verbatim(fs::canonicalize(target).expect("the canonical target"))
}

/// The variables a pin child reads, each set by its parent to the `OsStr` it
/// holds: the scratch root of the parent's fixture, its managed base and
/// private root, the case the child runs, and the run's canonical common
/// directory, which the child's `GIT_COMMON_DIR` names.
const PIN_ROOT: &str = "UPSTROKE_TEST_PIN_ROOT";
const PIN_BASE: &str = "UPSTROKE_TEST_PIN_BASE";
const PIN_PRIVATE: &str = "UPSTROKE_TEST_PIN_PRIVATE";
const PIN_CASE: &str = "UPSTROKE_TEST_PIN_CASE";
const PIN_COMMON: &str = "UPSTROKE_TEST_PIN_COMMON";

/// The identity of the snapshot T-PIN-1's parent added, handed to its child:
/// its name, its checkout and the commit its HEAD names, as the handle's own
/// getters return them, and the handle as `Debug` renders it.
const PIN_SNAPSHOT_NAME: &str = "UPSTROKE_TEST_PIN_SNAPSHOT_NAME";
const PIN_SNAPSHOT_PATH: &str = "UPSTROKE_TEST_PIN_SNAPSHOT_PATH";
const PIN_SNAPSHOT_HEAD: &str = "UPSTROKE_TEST_PIN_SNAPSHOT_HEAD";
const PIN_SNAPSHOT_DEBUG: &str = "UPSTROKE_TEST_PIN_SNAPSHOT_DEBUG";

/// Run pin child `test` for `case` over `fixture`, whose store
/// [`link_store_to`] has linked, with `handed` beside the handoff, and say
/// whether it passed: `Ok` only when libtest reports the child's one test
/// passed, within [`super::fixture::LINK_BOUND`], and the child then exits with
/// success, so every assertion it makes held. Otherwise the error says what
/// the child reported, how it ended and what its stderr holds.
///
/// The child is a [`super::fixture::LinkedChild`] of this binary, which runs
/// on every platform. Its environment is this process's, with `GIT_COMMON_DIR`
/// set to the run's canonical common directory, an absolute path, and each
/// handed variable set to the `OsStr` itself. The child adopts no fixture:
/// this process owns `fixture`, and its tree is reclaimed here once the child
/// is gone.
fn run_pin_child(
    test: &str,
    fixture: &Fixture,
    case: &str,
    handed: &[(&str, &OsStr)],
) -> Result<(), String> {
    let common = fixture.manager.common_git_dir();
    let mut env = vec![
        (COMMON_DIR, common.as_os_str()),
        (PIN_ROOT, fixture.root.as_os_str()),
        (PIN_BASE, fixture.base.as_os_str()),
        (PIN_PRIVATE, fixture.private.as_os_str()),
        (PIN_CASE, OsStr::new(case)),
        (PIN_COMMON, common.as_os_str()),
    ];
    env.extend_from_slice(handed);
    let test = format!("workspace_manager::tests::{test}");
    let stderr = fixture.root.join("pin-child.stderr");
    let (child, lines) = super::fixture::LinkedChild::spawn(&test, &env, &stderr);
    let deadline = std::time::Instant::now() + super::fixture::LINK_BOUND;
    let mut said = Vec::new();
    let result = loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        match lines.recv_timeout(left) {
            Ok(line) if line.contains("test result:") => break Some(line),
            Ok(line) => said.push(line),
            Err(_) => break None,
        }
    };
    let ended = result
        .as_ref()
        .and_then(|_| child.wait_within(super::fixture::LINK_BOUND));
    match (&result, ended) {
        (Some(line), Some(status))
            if line.contains("test result: ok. 1 passed; 0 failed") && status.success() =>
        {
            Ok(())
        }
        _ => Err(format!(
            "{test} did not pass: its result {result:?}, its exit {ended:?}, its other lines \
             {said:?}; its stderr:\n{}",
            fs::read_to_string(&stderr).unwrap_or_default()
        )),
    }
}

/// What a pin child is handed ([`PIN_ROOT`] and the rest), each value read as
/// the `OsString` its parent set, none converted. Every one is required: a pin
/// child runs only under its parent, and one started without them fails rather
/// than passing with nothing asserted.
struct PinChild {
    root: PathBuf,
    base: PathBuf,
    private: PathBuf,
    case: OsString,
    common: PathBuf,
}

impl PinChild {
    /// The handoff, once this process's `GIT_COMMON_DIR` is found to name the
    /// handed common directory exactly, as an absolute path: the configuration
    /// R5's start check admits for a store linked out of it (R-C-REGISTRY part
    /// 2).
    fn handed() -> Self {
        let child = Self {
            root: PathBuf::from(pin_variable(PIN_ROOT)),
            base: PathBuf::from(pin_variable(PIN_BASE)),
            private: PathBuf::from(pin_variable(PIN_PRIVATE)),
            case: pin_variable(PIN_CASE),
            common: PathBuf::from(pin_variable(PIN_COMMON)),
        };
        assert!(
            child.common.is_absolute(),
            "the run's common directory is handed as an absolute path: {}",
            child.common.display()
        );
        assert_eq!(
            std::env::var_os(COMMON_DIR).as_deref(),
            Some(child.common.as_os_str()),
            "the child inherits the run's canonical common directory as its `GIT_COMMON_DIR`"
        );
        child
    }

    /// The entry of `cases` whose label is the case the parent named, matched
    /// exactly against the `OsString` it set.
    fn case_of<T: Copy, const N: usize>(&self, cases: [(&'static str, T); N]) -> (&'static str, T) {
        cases
            .into_iter()
            .find(|(label, _)| self.case.as_os_str() == OsStr::new(label))
            .unwrap_or_else(|| panic!("a case its parent runs, not {:?}", self.case))
    }

    /// The manager the parent's fixture holds, run `RUN_ID` and incarnation
    /// `inc-1` over its base and private root, derived here, where the store is
    /// the link the parent planted. `what` is why it must derive, and its common
    /// git dir must be the handed one.
    fn derive(&self, what: &str) -> WorkspaceManager {
        let manager =
            WorkspaceManager::derive(&self.base, &self.private, super::fixture::RUN_ID, "inc-1")
                .expect(what);
        assert_eq!(
            manager.common_git_dir(),
            self.common.as_path(),
            "the manager is derived over the run's canonical common directory"
        );
        manager
    }

    /// The snapshot T-PIN-1's parent added, rebuilt here from the identity it
    /// handed over ([`PIN_SNAPSHOT_NAME`] and the rest) through the funnel's own
    /// `Snapshot::new` and `SnapshotHead::Existing`, and checked against that
    /// snapshot: `name` is built by the constructor the parent's add was given,
    /// and the rebuilt handle's getters return the name, checkout and HEAD the
    /// parent's handle returned, its HEAD the existing commit the add was given.
    /// The rebuilt handle is also the parent's field for field, as `Debug`
    /// renders both in this one binary.
    fn snapshot(&self, name: SnapshotName, tag: &str) -> Snapshot {
        let path = PathBuf::from(pin_variable(PIN_SNAPSHOT_PATH));
        let head = pin_variable(PIN_SNAPSHOT_HEAD)
            .into_string()
            .unwrap_or_else(|head| panic!("{tag}: an object id is ASCII: {head:?}"));
        let rebuilt = Snapshot::new(name, path.clone(), SnapshotHead::Existing(oid(&head)));
        let Slot::Snapshot { name } = rebuilt.slot() else {
            panic!("{tag}: a snapshot's slot is a snapshot slot: {rebuilt:?}");
        };
        assert!(
            pin_variable(PIN_SNAPSHOT_NAME).as_os_str() == OsStr::new(name.as_str())
                && rebuilt.path() == path
                && rebuilt.head().as_str() == head
                && rebuilt.ephemeral().is_none(),
            "{tag}: the rebuilt handle names the snapshot the parent's add returned, its checkout \
             and its HEAD, the existing commit the add was given: {rebuilt:?}"
        );
        let rendered = pin_variable(PIN_SNAPSHOT_DEBUG)
            .into_string()
            .unwrap_or_else(|rendered| panic!("{tag}: a rendered handle is UTF-8: {rendered:?}"));
        assert_eq!(
            format!("{rebuilt:?}"),
            rendered,
            "{tag}: the rebuilt handle is the parent's, field for field"
        );
        rebuilt
    }
}

/// Pin variable `name`, as its parent set it.
fn pin_variable(name: &str) -> OsString {
    std::env::var_os(name).unwrap_or_else(|| panic!("{name} is set by the pin child's parent"))
}

/// The store is still a link, and still resolves to the pinned `target`.
fn assert_pinned_link(store: &Path, target: &Path, tag: &str) {
    let metadata = fs::symlink_metadata(store)
        .unwrap_or_else(|error| panic!("{tag}: the store's link is kept: {error}"));
    assert!(
        is_reparse_point(&metadata),
        "{tag}: the store is still a link"
    );
    assert_eq!(
        strip_verbatim(fs::canonicalize(store).expect("the store resolves")),
        target,
        "{tag}: and it still resolves to the pinned target"
    );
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

/// What a test makes of a pinned store.
#[derive(Debug, Clone, Copy)]
enum StoreLoss {
    /// The link removed.
    Removed,
    /// The link replaced by a plain directory holding a copy of the bound
    /// entry.
    PlainDirectory,
    /// The link re-pointed to `substitute`, holding a copy of the bound entry.
    Repointed,
}

/// `loss` made of `store` now. A plain directory, or the substitute a
/// re-pointed link names, holds a copy of `entry`, the bound registration,
/// under its own name.
fn lose_store(store: &Path, entry: &Path, loss: StoreLoss, substitute: &Path) {
    let name = entry.file_name().expect("an entry name");
    super::fixture::unlink_directory(store);
    match loss {
        StoreLoss::Removed => {}
        StoreLoss::PlainDirectory => copy_entry(entry, &store.join(name)),
        StoreLoss::Repointed => {
            copy_entry(entry, &substitute.join(name));
            plant_directory_link(substitute, store);
        }
    }
}

/// [`lose_store`] at the removal's `Before` hook: after its scan bound the
/// registration through the pinned link, before anything is removed.
struct LoseStoreAtBefore {
    site: EffectSiteId,
    store: PathBuf,
    entry: PathBuf,
    loss: StoreLoss,
    substitute: PathBuf,
}

impl EffectHooks for LoseStoreAtBefore {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        if site == self.site && phase == HookPhase::Before {
            lose_store(&self.store, &self.entry, self.loss, &self.substitute);
        }
        Injection::Proceed
    }

    fn refusal_cause(&self) -> Option<String> {
        None
    }
}

/// T-PIN-1, the pinned store's removals: a store that was a link when the
/// manager was derived has the registrations its removals bound deleted below
/// the pinned target, a snapshot's and a task worktree's, and keeps the link,
/// the target, and every entry no removal bound: another repository's
/// registration beside them, and then the emptied target itself. The target is
/// another repository's store, the adopted layout, and then a directory of no
/// repository, since the pin is unconditional. The registrations are Git's
/// own, made in this process over the ordinary store and moved with it
/// ([`link_store_to`]), and the other repository is made here too, all before
/// anything is inherited.
///
/// **Admission.** With nothing inherited, R5's start check refuses to derive a
/// manager over either layout (R-C-REGISTRY part 1). Each layout's manager is
/// therefore derived, and its removals made, in a [`pinned_store_removals_child`]
/// that inherits the run's canonical common directory as an absolute
/// `GIT_COMMON_DIR`, which the check admits (part 2). That the removals read no
/// `GIT_COMMON_DIR` is a claim of their source, which these runs do not
/// witness. The snapshot this process's `add_snapshot` returned is handed to
/// the child by its identity, and the child removes it through
/// `remove_snapshot`, on the handle it rebuilds from that identity.
#[test]
fn a_store_linked_before_derive_removes_only_its_bound_registrations_and_keeps_link_and_target() {
    let mut cases: Vec<(String, Result<(), String>)> = Vec::new();
    for (tag, repository) in PINNED_REMOVAL_LAYOUTS {
        let fixture = Fixture::created(tag);
        fixture.add_task(&mut NoHooks, "alpha", 1);
        fixture.add_task(&mut NoHooks, "beta", 1);
        let gate = fixture
            .manager
            .add_snapshot(
                &mut NoHooks,
                &SnapshotName::gates(0, 1, 1),
                &SnapshotInput::Commit(oid(&fixture.head)),
            )
            .unwrap_or_else(|error| panic!("{tag}: the snapshot's add: {error}"));
        let Slot::Snapshot { name } = gate.slot() else {
            panic!("{tag}: a snapshot's slot is a snapshot slot: {gate:?}");
        };
        assert!(
            gate.ephemeral().is_none(),
            "{tag}: the snapshot of a commit names that existing commit: {gate:?}"
        );
        if repository {
            let other = fixture.root.join("other");
            create_dir(&other);
            git(&other, &["init", "-q", "-b", "main"]);
        }
        link_store_to(&fixture, &pinned_removal_target(&fixture.root, repository));
        let rendered = format!("{gate:?}");
        let outcome = run_pin_child(
            "pinned_store_removals_child",
            &fixture,
            tag,
            &[
                (PIN_SNAPSHOT_NAME, OsStr::new(name.as_str())),
                (PIN_SNAPSHOT_PATH, gate.path().as_os_str()),
                (PIN_SNAPSHOT_HEAD, OsStr::new(gate.head().as_str())),
                (PIN_SNAPSHOT_DEBUG, OsStr::new(&rendered)),
            ],
        );
        cases.push((tag.to_owned(), outcome));
    }
    report_cases(&cases);
}

/// T-PIN-1's two layouts, each with whether its target is another
/// repository's store.
const PINNED_REMOVAL_LAYOUTS: [(&str, bool); 2] =
    [("pinned-repository", true), ("pinned-directory", false)];

/// Where T-PIN-1 moves the store: the store of the repository at
/// `<root>/other`, or `<root>/any-directory`.
fn pinned_removal_target(root: &Path, repository: bool) -> PathBuf {
    if repository {
        root.join("other").join(".git").join("worktrees")
    } else {
        root.join("any-directory")
    }
}

/// The child of
/// [`a_store_linked_before_derive_removes_only_its_bound_registrations_and_keeps_link_and_target`]:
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

/// T-PIN-2's cases: what is made of the pinned store, whether at the removal's
/// `Before` hook rather than before its scan, and what the refusal must say the
/// store is now.
const PIN_LOSS_CASES: [(&str, (StoreLoss, bool, &str)); 5] = [
    (
        "re-pointed at the hook",
        (StoreLoss::Repointed, true, "now resolves to"),
    ),
    (
        "a plain directory at the hook",
        (
            StoreLoss::PlainDirectory,
            true,
            "is now a plain directory, not a link",
        ),
    ),
    ("removed at the hook", (StoreLoss::Removed, true, "is gone")),
    (
        "re-pointed before the scan",
        (StoreLoss::Repointed, false, "now resolves to"),
    ),
    (
        "a plain directory before the scan",
        (
            StoreLoss::PlainDirectory,
            false,
            "is now a plain directory, not a link",
        ),
    ),
];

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

/// T-PIN-3: below the pinned target the walk is the original one. The bound
/// entry, its `gitdir` or its `locked` exchanged at the `Before` hook for a
/// link to a victim refuses the removal, naming that component, before the
/// checkout is touched, with the victim untouched. The two file links need a
/// symlink, which the Windows guest's test user cannot make, so they run on
/// Unix.
///
/// **Admission.** The registration is made in this process, which inherits
/// nothing. Each case's manager is derived, and its removal run, in a
/// [`link_below_pinned_target_child`] that inherits the run's canonical common
/// directory as an absolute `GIT_COMMON_DIR`: with nothing inherited R5's
/// start check refuses the derivation over this store, linked out of the
/// common directory.
#[test]
fn a_link_planted_below_a_pinned_target_at_the_before_hook_refuses_the_removal() {
    let mut cases: Vec<(String, Result<(), String>)> = Vec::new();
    for (index, (case, name)) in LINK_BELOW_TARGET_CASES.into_iter().enumerate() {
        let file_link = !name.is_empty();
        if file_link && cfg!(windows) {
            continue;
        }
        let fixture = Fixture::created(&format!("pin-inside-{index}"));
        fixture.add_task(&mut NoHooks, "alpha", 1);
        link_store_to(&fixture, &fixture.root.join("pinned"));
        let outcome = run_pin_child("link_below_pinned_target_child", &fixture, case, &[]);
        cases.push((case.to_owned(), outcome));
    }
    report_cases(&cases);
}

/// T-PIN-3's cases: what of the bound entry is exchanged for a link, named for
/// the record. The empty name is the entry itself.
const LINK_BELOW_TARGET_CASES: [(&str, &str); 3] = [
    ("the entry", ""),
    ("its gitdir", "gitdir"),
    ("its locked", "locked"),
];

/// The child of
/// [`a_link_planted_below_a_pinned_target_at_the_before_hook_refuses_the_removal`]:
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
    let manager = handed.derive("derive the manager over the linked store");
    let slot = Slot::Task {
        key: "alpha".to_owned(),
        generation: 1,
    };
    let checkout = manager.slot_path(&slot);
    let target = pinned_target(&handed.root.join("pinned"));
    let name = checkout.file_name().expect("a checkout name").to_owned();
    let victim = handed.root.join("victim");
    copy_entry(&target.join(&name), &victim.join(&name));
    let victim_before = snapshot(&victim.join(&name));
    let original_before = snapshot(&target.join(&name));
    let checkout_before = snapshot(&checkout);
    let moved = target.with_extension("moved-away");
    let mut hooks = SubstituteAtBefore {
        site: slot.remove_site(),
        target: target.clone(),
        moved: moved.clone(),
        victim: victim.clone(),
        file_link: false,
    };
    let error = manager
        .remove_worktree(&mut hooks, &slot)
        .expect_err("an exchanged target refuses");
    let message = refusal_of(&error);
    assert!(
        message.contains("when this run's manager was derived")
            && message.contains("now resolves to"),
        "the refusal names the store's new resolution: {message}"
    );
    assert_eq!(
        snapshot(&victim.join(&name)),
        victim_before,
        "the victim is untouched"
    );
    assert_eq!(
        snapshot(&moved.join(&name)),
        original_before,
        "the original entry, moved aside with its target, is untouched"
    );
    assert_eq!(
        snapshot(&checkout),
        checkout_before,
        "the checkout is untouched"
    );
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

/// The variables an isolated work-tree-context child reads: the sequence it
/// runs, the scratch root it runs it in, and the canonical common directory the
/// sequence's `derive` must read.
#[cfg(unix)]
const CONTEXT_SEQUENCE: &str = "UPSTROKE_WORK_TREE_CONTEXT_SEQUENCE";
#[cfg(unix)]
const CONTEXT_ROOT: &str = "UPSTROKE_WORK_TREE_CONTEXT_ROOT";
#[cfg(unix)]
const CONTEXT_COMMON: &str = "UPSTROKE_WORK_TREE_CONTEXT_COMMON";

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

/// Every path under `at` with its bytes, sorted: two equal results mean
/// nothing under `at` was written between them. An absent `at` is empty.
#[cfg(unix)]
fn context_tree_bytes(at: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    fn walk(at: &Path, into: &mut Vec<(PathBuf, Vec<u8>)>) {
        let Ok(metadata) = fs::symlink_metadata(at) else {
            return;
        };
        if metadata.is_dir() {
            into.push((at.to_path_buf(), Vec::new()));
            let mut entries: Vec<PathBuf> = fs::read_dir(at)
                .expect("read a watched directory")
                .map(|entry| entry.expect("a directory entry").path())
                .collect();
            entries.sort();
            for entry in entries {
                walk(&entry, into);
            }
        } else {
            into.push((at.to_path_buf(), fs::read(at).expect("read a watched file")));
        }
    }
    let mut bytes = Vec::new();
    walk(at, &mut bytes);
    bytes
}

/// A topology worker in `slot`: `git <args>` as an `Implement` role through
/// `runner`, which composes the role's environment the way a production
/// runner would.
#[cfg(unix)]
fn context_worker(
    runner: &crate::runner::host::HostRunner,
    slot: &Path,
    args: &[&str],
) -> crate::agent::ProcessOutput {
    use crate::runner::Runner as _;

    let command = args
        .iter()
        .fold(crate::runner::CommandSpec::new("git"), |spec, arg| {
            spec.arg(*arg)
        });
    let request = crate::runner::worker_request(
        command,
        slot.to_path_buf(),
        crate::runner::AgentId::new(crate::agent::claude::ADAPTER_ID),
        std::time::Duration::from_secs(60),
        crate::runner::invocation::InvocationId::attempt(
            crate::topology::registry::TaskKey(0),
            crate::topology::events::GenerationId(0),
            crate::topology::events::AttemptNumber(1),
            crate::runner::invocation::AttemptRole::Worker,
            0,
        ),
    );
    runner
        .run_blocking(&request)
        .unwrap_or_else(|error| panic!("the worker in {}: {args:?}: {error}", slot.display()))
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
    let sequence = sequence.to_string_lossy().into_owned();
    let root = PathBuf::from(std::env::var_os(CONTEXT_ROOT).expect("the scratch root"));
    let private = root.join("private");
    let base = match sequence.as_str() {
        "D1" => root.join("A/work"),
        "newline" => root.join("repo\nname"),
        "C4" => root.join("base"),
        "C5" => root.join("checkouts/user/x/y/z/base"),
        _ => root.join("managed"),
    };
    let head = git(&base, &["rev-parse", "HEAD"]);
    let manager = WorkspaceManager::derive(&base, &private, super::fixture::RUN_ID, "inc-context")
        .unwrap_or_else(|error| panic!("{sequence}: derive: {error}"));
    if matches!(sequence.as_str(), "D1" | "C4" | "C5") {
        assert_eq!(
            manager.common_git_dir(),
            Path::new(&std::env::var_os(CONTEXT_COMMON).expect("the common directory")),
            "{sequence}: derive reads the common directory the inherited names select"
        );
    }
    manager
        .create_execution_root(&mut NoHooks)
        .expect("the execution root");
    let slot = Slot::Task {
        key: "context".to_owned(),
        generation: 1,
    };
    manager
        .write_intent(&mut NoHooks, &slot)
        .expect("the slot's intent");
    let path = manager
        .add_worktree(&mut NoHooks, &slot, &head)
        .unwrap_or_else(|error| panic!("{sequence}: the slot add: {error}"));
    match sequence.as_str() {
        "FUB-D9-ENV" => {
            assert!(
                context_own_index_lists(&path).contains("tracked.txt"),
                "{sequence}: the slot has an index of its own"
            );
        }
        "CR-1" => {
            let earlier =
                WorkspaceManager::derive(&base, &private, super::fixture::RUN_ID, "inc-earlier")
                    .expect("the earlier incarnation");
            let early = Slot::Task {
                key: "earlier".to_owned(),
                generation: 1,
            };
            earlier
                .write_intent(&mut NoHooks, &early)
                .expect("the earlier slot's intent");
            earlier
                .add_worktree(&mut NoHooks, &early, &head)
                .expect("the earlier slot");
            write_file(&path.join("paid.txt"), b"paid output\n");
            manager
                .candidate_stage(&mut NoHooks, &slot, &[])
                .expect("the successor stages its paid output");
            let side = git(&base, &["rev-parse", "side"]);
            earlier
                .repair_materialize(&mut NoHooks, &early, &side)
                .expect("the earlier incarnation's materialization");
            let captured = manager
                .candidate_write_tree(&mut NoHooks, &slot)
                .expect("the successor's capture");
            assert_eq!(
                git(&base, &["ls-tree", "--name-only", &captured]),
                "README.md\npaid.txt\ntracked.txt",
                "{sequence}: the successor's capture holds its paid output"
            );
        }
        "quiescence" => {
            let tree = git(&base, &["rev-parse", "HEAD^{tree}"]);
            write_file(&base.join("tracked.txt"), b"user staged after the add\n");
            git(&base, &["add", "tracked.txt"]);
            let verified = manager
                .quiescence(&path, &Quiescence::HoldsTree(tree))
                .expect("the quiescence read");
            assert!(
                verified.is_ok(),
                "{sequence}: the slot's own index holds the tree it was made at: {verified:?}"
            );
        }
        "newline" => {
            write_file(&path.join("worker-new.txt"), b"a file the worker made\n");
            let added = context_worker(
                &crate::runner::host::HostRunner::new(),
                &path,
                &["add", "worker-new.txt"],
            );
            assert_eq!(added.code, Some(0), "{sequence}: {added:?}");
            assert!(
                context_own_index_lists(&path).contains("worker-new.txt"),
                "{sequence}: the worker's add lands in the slot's own index"
            );
        }
        _ => {
            let include = private.join("git/recorded-objects.gitconfig");
            write_file(&include, crate::runner::host::RECORDED_OBJECTS_INCLUDE);
            let runner = crate::runner::host::HostRunner::new().with_environment(
                crate::runner::host::HostEnvironment::from_process().reading(
                    crate::runner::host::ObjectGraph::RecordedIn(
                        crate::runner::host::ManagedRepository::new(
                            manager.common_git_dir(),
                            &include,
                            crate::runner::host::GitdirRule::native(),
                        )
                        .expect("the run's repository"),
                    ),
                ),
            );
            write_file(&path.join("worker-new.txt"), b"a file the worker made\n");
            let added = context_worker(&runner, &path, &["add", "worker-new.txt"]);
            assert_eq!(added.code, Some(0), "{sequence}: {added:?}");
            manager
                .candidate_stage(&mut NoHooks, &slot, &[])
                .expect("the capture stages");
            let captured = manager
                .candidate_write_tree(&mut NoHooks, &slot)
                .expect("the capture writes its tree");
            let verified = manager
                .quiescence(&path, &Quiescence::HoldsTree(captured.clone()))
                .expect("the verification");
            assert!(
                verified.is_ok(),
                "{sequence}: the slot's verification reads the run's common directory: {verified:?}"
            );
            let commit = manager
                .candidate_commit_tree(&mut NoHooks, &captured, &head, "candidate")
                .unwrap_or_else(|error| panic!("{sequence}: the commit at the base: {error}"));
            assert!(
                manager
                    .object_exists(&commit)
                    .expect("the base reads its objects"),
                "{sequence}: the candidate commit is in the run's repository"
            );
            assert!(
                git(&base, &["ls-tree", "-r", "--name-only", &captured])
                    .lines()
                    .any(|line| line == "worker-new.txt"),
                "{sequence}: the capture holds the worker's file"
            );
        }
    }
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
    let base = root.join("managed");
    let head = git(&base, &["rev-parse", "HEAD"]);
    let manager = WorkspaceManager::derive(
        &base,
        &root.join("private"),
        super::fixture::RUN_ID,
        "inc-relative",
    )
    .expect("derive");
    assert_eq!(
        manager.common_git_dir(),
        Path::new(&std::env::var_os(CONTEXT_COMMON).expect("the common directory")),
        "derive reads the common directory the relative value names at the base"
    );
    manager
        .create_execution_root(&mut NoHooks)
        .expect("the execution root");
    let slot = Slot::Task {
        key: "relative".to_owned(),
        generation: 1,
    };
    let beside = manager
        .slot_path(&slot)
        .parent()
        .expect("the slot's namespace")
        .join("common");
    context_copy_tree(&root.join("common"), &beside);
    manager
        .write_intent(&mut NoHooks, &slot)
        .expect("the slot's intent");
    let path = manager
        .add_worktree(&mut NoHooks, &slot, &head)
        .expect("the slot add");
    let before = context_tree_bytes(&beside);
    write_file(&path.join("staged.txt"), b"staged in the slot\n");
    manager
        .candidate_stage(&mut NoHooks, &slot, &[])
        .expect("the capture stages");
    let captured = manager
        .candidate_write_tree(&mut NoHooks, &slot)
        .expect("the capture writes its tree");
    let verified = manager
        .quiescence(&path, &Quiescence::HoldsTree(captured.clone()))
        .expect("the verification");
    assert!(
        verified.is_ok(),
        "the common directory the verification reads in the slot is the base's: {verified:?}"
    );
    let commit = manager
        .candidate_commit_tree(&mut NoHooks, &captured, &head, "candidate")
        .expect("the commit at the base");
    assert_eq!(
        git(&base, &["rev-parse", &format!("{commit}^{{tree}}")]),
        captured,
        "the commit at the base holds the captured tree"
    );
    assert!(
        context_tree_bytes(&beside) == before,
        "the common directory beside the slot was written"
    );
}

// -----------------------------------------------------------------------
// R5: the two schema-4 start refusals (R-C-RELSTORE; R-C-REGISTRY part 1)
// -----------------------------------------------------------------------

/// What [`refuse_relative_repository_wide_values`] is given when the
/// coordinator inherits `name` alone of [`REPOSITORY_WIDE_PATHS`], holding
/// `value`.
fn only(name: &str, value: &OsStr) -> [(&'static str, Option<OsString>); 6] {
    REPOSITORY_WIDE_PATHS.map(|each| (each, (each == name).then(|| value.to_os_string())))
}

/// `rest` below a root the platform's rule calls absolute, spelt with no
/// backslash so that C-style quoting carries it unchanged: `/rest` on Unix,
/// `C:/rest` on Windows.
fn rooted(rest: &str) -> String {
    if cfg!(windows) {
        format!("C:/{rest}")
    } else {
        format!("/{rest}")
    }
}

/// How a case of [`staging_and_scrub::the_alternates_list_is_split_and_unquoted_exactly_as_git_does`]
/// ends.
#[derive(Debug)]
enum Classified {
    /// No entry refuses the list.
    Accepted,
    /// This decoded entry, which is not an absolute path, refuses it.
    Relative(String),
    /// An entry the check cannot classify exactly refuses it.
    Unclassified,
}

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

/// The names in `dir`, sorted; an absent `dir` has none.
#[cfg(unix)]
fn entry_names(dir: &Path) -> Vec<String> {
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

/// Whether `error` names `entry` and the `target` it resolves to.
fn assert_names_entry_and_target(error: &UpstrokeError, entry: &Path, target: &Path) {
    let message = refusal_of(error);
    assert!(
        message.contains(&entry.display().to_string())
            && message.contains(&format!("resolves to {}", target.display())),
        "the refusal names the entry and its target: {message}"
    );
}

/// A slot run under whatever this process inherited, through the manager's own
/// API: the slot add, a file the worker writes, the capture, and the commit at
/// the base. Its errors are returned rather than raised: the witnesses that run
/// it measure what it wrote before it failed closed, which under a relative
/// object directory is at the commit at the base, and under a linked registry
/// at the capture's guarded read.
#[cfg(unix)]
fn slot_run_writing_a_file(
    manager: &WorkspaceManager,
    base: &Path,
    key: &str,
) -> Result<(), UpstrokeError> {
    let head = git(base, &["rev-parse", "HEAD"]);
    let slot = Slot::Task {
        key: key.to_owned(),
        generation: 1,
    };
    manager.create_execution_root(&mut NoHooks)?;
    manager.write_intent(&mut NoHooks, &slot)?;
    let path = manager.add_worktree(&mut NoHooks, &slot, &head)?;
    write_file(&path.join("worker-new.txt"), b"a file the worker made\n");
    manager.candidate_stage(&mut NoHooks, &slot, &[])?;
    let captured = manager.candidate_write_tree(&mut NoHooks, &slot)?;
    manager.candidate_commit_tree(&mut NoHooks, &captured, &head, "candidate")?;
    Ok(())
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

/// What a relative-name child prints, before the error, when `derive` returns
/// one.
#[cfg(unix)]
const DERIVE_ERROR: &str = "UPSTROKE_R5_DERIVE_ERROR: ";

/// What a relative-name child prints when `derive` returns a manager.
#[cfg(unix)]
const DERIVE_DERIVED: &str = "UPSTROKE_R5_DERIVE_DERIVED";

/// The managed checkout, private root and clean execution root of the
/// relative-name `derive` witnesses, made in this process's own environment,
/// which sets none of the names.
#[cfg(unix)]
struct RelativeNameLayout {
    /// The scratch tree that holds them, whose path is the children's root.
    tree: crate::rundir::scratch_tree::ScratchTree,
    /// The manager derived over them, whose execution root must stay empty.
    manager: WorkspaceManager,
    /// The run's object store, canonical: an absolute value that names it.
    store: PathBuf,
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

/// One relative-name case: `derive` over the layout's managed checkout in an
/// isolated child whose environment carries `name` holding `value`. The child's
/// report, once it has run and the execution root still holds no intent and no
/// slot.
#[cfg(unix)]
fn derive_in_a_child(layout: &RelativeNameLayout, name: &str, value: &OsStr) -> String {
    let label = format!("`{name}={}`", Path::new(value).display());
    let ended = crate::agent::proc::test_support::run_test_isolated(
        "workspace_manager::tests::relative_name_derive_helper",
        &[
            (name, value),
            (CONTEXT_ROOT, layout.tree.path().as_os_str()),
        ],
        std::time::Duration::from_secs(180),
    );
    assert!(
        ended.status.is_some_and(|status| status.success()) && ended.stdout.contains("1 passed"),
        "{label}: {ended}"
    );
    let root = layout.manager.execution_root();
    assert!(
        entry_names(&root.join("intents")).is_empty()
            && entry_names(&root.join("tasks")).is_empty(),
        "{label}: no intent and no slot"
    );
    ended.stdout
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

/// The scope a `core_ignorecase_helper` child measures, and where it records
/// that it ran.
const IGNORECASE_SCOPE: &str = "UPSTROKE_D7_IGNORECASE_SCOPE";
const IGNORECASE_MARKER: &str = "UPSTROKE_D7_IGNORECASE_MARKER";

#[test]
#[ignore = "subprocess helper"]
fn core_ignorecase_helper() {
    if std::env::var_os(REPLACEMENT_WITNESS).is_none() {
        return;
    }
    let scope = std::env::var(IGNORECASE_SCOPE).expect("the scope this child measures");
    let marker = PathBuf::from(std::env::var_os(IGNORECASE_MARKER).expect("the marker"));
    write_file(&marker, b"ran\n");
    let read = |configure: &dyn Fn(&Fixture)| {
        let fixture = Fixture::new("d7-ignorecase");
        // The fixture-local unset baseline (root's
        // PR12-D7-UNSET-FIXTURE-PRECONDITION). `git init` writes
        // `core.ignorecase = true` into a repository it creates on a folding
        // filesystem, and neither the neutral environment nor the pinned
        // global file reaches that. So the key is taken out of this fixture's
        // own file, and its absence there is checked, before the case applies
        // its configuration. Only the new fixture's file is written, and the
        // child's global or environment challenge is left as it was.
        let unset = git_out(
            &fixture.base,
            &["config", "--local", "--unset-all", "core.ignorecase"],
        );
        assert!(
            matches!(unset.status.code(), Some(0 | 5)),
            "clearing the fixture's own core.ignorecase: {unset:?}"
        );
        let left = git_out(
            &fixture.base,
            &["config", "--local", "--get-all", "core.ignorecase"],
        );
        assert_eq!(
            left.status.code(),
            Some(1),
            "the baseline: the fixture's own file sets no core.ignorecase: {left:?}"
        );
        configure(&fixture);
        fixture.manager.core_ignorecase()
    };
    let local = |value: &'static str| {
        move |fixture: &Fixture| {
            git(&fixture.base, &["config", "core.ignorecase", value]);
        }
    };
    let included = |value: Option<&'static str>| {
        move |fixture: &Fixture| {
            let file = fixture.root.join("included.gitconfig");
            let text = value.map_or_else(String::new, |value| {
                format!("[core]\n\tignorecase = {value}\n")
            });
            write_file(&file, text.as_bytes());
            write_include_path(&fixture.base.join(".git").join("config"), &file);
        }
    };
    match scope.as_str() {
        "neutral" => {
            assert_eq!(read(&|_| {}).expect("an unset key reads"), None);
            assert_eq!(read(&local("true")).expect("reads"), Some(true));
            assert_eq!(read(&local("false")).expect("reads"), Some(false));
            assert_eq!(
                read(&local("yes")).expect("reads"),
                Some(true),
                "Git's own boolean spellings"
            );
            assert_eq!(
                read(&included(Some("true"))).expect("reads"),
                Some(true),
                "a file the repository's config includes"
            );
            assert_eq!(
                read(&included(None)).expect("reads"),
                None,
                "the control: the same include, without the key"
            );
            let malformed = read(&local("sometimes")).expect_err("a value that is not a boolean");
            assert!(
                malformed.to_string().contains("core.ignorecase"),
                "{malformed}"
            );
            let unparseable = read(&|fixture: &Fixture| {
                let config = fixture.base.join(".git").join("config");
                let mut text = fs::read_to_string(&config).expect("the repository's config");
                text.push_str("[core\n");
                write_file(&config, text.as_bytes());
            })
            .expect_err("a configuration file Git cannot parse");
            assert!(
                unparseable.to_string().contains("ended Some("),
                "{unparseable}"
            );
        }
        "global" => {
            assert_eq!(
                read(&|_| {}).expect("reads"),
                Some(true),
                "the fixture's global file sets it, and nothing outranks it"
            );
            assert_eq!(
                read(&local("false")).expect("reads"),
                Some(false),
                "the repository's own file outranks the global one"
            );
        }
        "environment" => {
            assert_eq!(read(&|_| {}).expect("reads"), Some(true));
            assert_eq!(
                read(&local("false")).expect("reads"),
                Some(true),
                "the environment's pair outranks the repository's own file"
            );
        }
        other => panic!("no scope `{other}`"),
    }
}
