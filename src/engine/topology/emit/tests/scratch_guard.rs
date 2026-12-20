use std::ops::Deref;
use std::panic::AssertUnwindSafe;

use super::*;
use crate::rundir::NoHooks;
use crate::rundir::scratch_tree::{
    ScratchReclaimFailure, ScratchTree, ScratchTreeOwnership, acquire, proves_absent,
    refuse_to_reclaim, remove_scratch_tree, report_reclaim_failure,
};

// ---------------------------------------------------------------------------
// The scratch tree these fixtures own
// ---------------------------------------------------------------------------

/// What a refused reclaim leaves behind.
///
/// **The token**, because a reclaim that did not happen returns it rather than
/// dropping it ([`ScratchReclaimFailure::into_token`]): a refusal does not say
/// whether the tree is still there, so nothing may treat it as gone and somebody
/// has to keep owning it. A `Drop` cannot return anything, so it parks the
/// token here and the witness that arranged the refusal re-arms a guard over it.
///
/// **A copy of what the arm did with the report**, so that a witness can assert
/// on it. This is an *extra* channel and never the only one: every fixture's
/// report goes out through the scratch subsystem's reporter or is raised, and
/// `PR78-EMIT-UNWIND-REPORT-LOST` is what it cost when this slot was the whole
/// of it — an ordinary fixture holds no external handle on its own slot, so the
/// slot died with the tree's owner and the refusal went unreported.
#[derive(Debug, Default)]
struct Parked {
    /// The token handed back, for the holder to reclaim with.
    token: Option<ScratchTreeOwnership>,
    /// What the arm that ran did with the report.
    reported: Option<Report>,
}

/// What became of a refused reclaim's report.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Report {
    /// Raised, on the normal path, where a panic is the report.
    Raised(String),
    /// Handed to [`report_reclaim_failure`] on the unwinding path, where a
    /// panic would abort the process — with what the reporter answered.
    Reported {
        /// The line the subsystem was asked to write.
        message: String,
        /// Whether it managed to. A `false` here is suppressed, not raised.
        delivered: bool,
    },
}

/// The slot itself, shared with whoever holds the [`Scratch`].
/// A witness can outlive the guard. One lock keeps the returned token and
/// its report together across that handoff.
type ParkedSlot = Arc<Mutex<Parked>>;

/// What a reclaim did.
enum Reclaimed {
    /// The tree is gone and the token is spent.
    Done,
    /// The reclaim was refused and the token came back. That says nothing about
    /// whether the tree is still there: on [`spend`]'s path the refusal follows
    /// something the funnel checked or observed, and on [`refuses`]'s nothing
    /// was observed at all. **Slice 1's own refusal**, carrying the token
    /// it handed back and the error slice 1 recorded: on [`spend`]'s path, what
    /// the identity check, the remover or the root-absence observation
    /// answered; on [`refuses`]'s, the synthetic `PermissionDenied` that
    /// [`refuse_to_reclaim`] builds without touching the filesystem. Nothing
    /// here fabricates one: the only way to build this variant is to be given a
    /// [`ScratchReclaimFailure`].
    Refused(ScratchReclaimFailure),
}

/// How a [`Scratch`] spends its token.
///
/// A function pointer rather than a hook site: three witnesses need a reclaim
/// that fails, and giving the engine a registration point for a test's benefit
/// would put a production seam in the tree. It selects between the two whole
/// operations `scratch_tree` exports — [`remove_scratch_tree`] and
/// [`refuse_to_reclaim`] — and carries no path and no removal behaviour of its
/// own, so it is a choice between funnels rather than a callback into one.
type Reclaim = fn(ScratchTreeOwnership) -> Reclaimed;

/// The real reclaim, and the only one any fixture uses.
///
/// [`remove_scratch_tree`] is slice 1's test-only funnel: it takes the token
/// **by value**, so the call spends it and it cannot authorise a second
/// deletion, and it removes the token's own root rather than any path this file
/// could name, once that root's current directory matches the identity the
/// token captured. It succeeds only on an **observed absent root**: a fresh
/// stat of the root itself that answers `NotFound` ([`proves_absent`]). A
/// remover's own `NotFound` can name a child and is not that proof, and nor is
/// a remover's `Ok(())`; every other outcome — a refused identity check, a
/// removal error, a root whose absence the stat did not prove — comes back
/// carrying the token.
fn spend(token: ScratchTreeOwnership) -> Reclaimed {
    match remove_scratch_tree(token) {
        Ok(()) => Reclaimed::Done,
        Err(failure) => Reclaimed::Refused(failure),
    }
}

/// A reclaim that refuses, deterministically and on every platform.
///
/// **The refusal is slice 1's, not this file's, and it is synthetic.**
/// [`refuse_to_reclaim`] does not drive [`remove_scratch_tree`]'s funnel: it
/// builds a `PermissionDenied` [`ScratchReclaimFailure`] around the by-value
/// token, unchanged, and runs no filesystem operation — no identity check, no
/// removal, no observation of the root — so it refuses even an absent root.
/// The failure the witness unpacks is therefore one slice 1 built, and the
/// token it carries is the token handed in, its original claim intact. What
/// the three cleanup-failure witnesses exercise is this file's handling of a
/// refusal — the report, the parked token, the re-armed guard — and not the
/// reclaim path: a real reclaim is [`spend`]'s, and succeeds only on an
/// observed absent root. An earlier revision fabricated that variant here; a
/// hand-built refusal proves only that the hand that built it agreed with
/// itself.
///
/// **This file supplies no remover, and cannot.** `refuse_to_reclaim` takes no
/// path and no callback and has no success case in its return type, so the only
/// authority it hands over is the authority to fail. An earlier revision reached
/// a crate-visible generic funnel instead, under which any caller's remover
/// could have deleted an ancestor of the root it was given, ignored that root
/// and deleted something else, or returned `Ok(())` having removed nothing —
/// which last reports a live tree as reclaimed. `PR78-SCRATCH-REMOVER-SEAM-AUTHORITY`.
///
/// A deterministic refusal is what a witness has to have: `src/engine/topology/**`
/// is a `TOPOLOGY_MODULE`, so no raw `fs` call here can arrange an unwritable
/// directory, and the shapes that fail without one — an open handle, the
/// process's own working directory — fail on Windows and succeed on Linux. A
/// witness that is a witness on one host is not one.
fn refuses(token: ScratchTreeOwnership) -> Reclaimed {
    Reclaimed::Refused(refuse_to_reclaim(token))
}

/// The single owner of one scratch tree: one token, one reclaim, one `Drop`.
struct OwnedTree {
    /// The token's root, kept beside the token so a witness can still name the
    /// tree after `Drop` has spent it. **A label, never a path a reclaim
    /// names** — [`remove_scratch_tree`] removes the token's own root and takes
    /// no path from this file at all.
    root: PathBuf,
    /// The run directories beneath that root.
    paths: RunPaths,
    /// **Exactly one token, and it is not `Clone`.** `Some` until `Drop` takes
    /// it; there is no other state, and no second copy anywhere.
    token: Option<ScratchTreeOwnership>,
    /// [`spend`] everywhere except the three cleanup-failure witnesses.
    reclaim: Reclaim,
    /// Where a refused reclaim leaves the token it got back, and its reason.
    parked: ParkedSlot,
}

impl Drop for OwnedTree {
    fn drop(&mut self) {
        let Some(token) = self.token.take() else {
            // Unreachable: nothing else takes the token. Returning is the safe
            // direction regardless — a bookkeeping slip must not be the thing
            // that aborts a run.
            return;
        };
        match (self.reclaim)(token) {
            Reclaimed::Done => {}
            Reclaimed::Refused(failure) => {
                // Both halves come off slice 1's own failure: the root it
                // recorded when it built the refusal, and the error it was
                // given. Only then is the token taken back out of it.
                let message = format!(
                    "scratch tree {} was not reclaimed: {}",
                    failure.root().display(),
                    failure.source()
                );
                // The report goes out FIRST, and on the unwinding path it goes
                // out through the scratch subsystem's own fallible reporter —
                // the one channel an ordinary fixture has. Nothing here depends
                // on somebody holding a handle on the slot below.
                let record = if std::thread::panicking() {
                    // SUPPRESSED, and only here, and explicitly. The reporter
                    // returns its write error rather than raising it, because
                    // this runs while the thread is already unwinding and a
                    // panic there aborts the process — which would replace the
                    // diagnosis of whatever actually failed with nothing at all.
                    // `PR77-SCRATCH-UNWIND-REPORT-PANICS`. There is genuinely
                    // nothing to do with the error: the channel that would carry
                    // a complaint is the one that just failed. It is matched
                    // rather than discarded so that a future arm which *could*
                    // act has a place to be written.
                    let delivered = match report_reclaim_failure(&failure) {
                        Ok(()) => true,
                        Err(_reporting_failed) => false,
                    };
                    Report::Reported {
                        message: message.clone(),
                        delivered,
                    }
                } else {
                    Report::Raised(message.clone())
                };
                let token = failure.into_token();
                // Then the token, and a copy of the record, for a witness that
                // holds this slot. Both before either arm below runs, so the
                // holder has something to reclaim with whichever way this exits.
                {
                    let mut parked = self
                        .parked
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    parked.token = Some(token);
                    parked.reported = Some(record);
                }
                if std::thread::panicking() {
                    // SUPPRESSED, and only here. A panic raised while the thread
                    // is already unwinding aborts the process, which would
                    // replace the failing assertion's report with nothing at all
                    // — the leak would cost the diagnosis of whatever actually
                    // failed.
                    //
                    // Already reported, above, on the subsystem's reporter.
                    // `let _ =` on the reclaim's outcome would read the same
                    // here and make a leaked tree invisible on *every* path,
                    // the one below included; the match is why it cannot.
                } else {
                    panic!("{message}");
                }
            }
        }
    }
}

/// A run-directory tree this file owns outright, reclaimed on both exits.
///
/// # The root is created, never found
///
/// [`acquire`] mints it with a non-recursive, exclusive `fs::create_dir` under
/// a name carrying a fresh ULID, so the call succeeds only if nothing was
/// there at acquisition. The token pins that directory's identity. Access
/// through this fixture and reclaim check the current pathname against it;
/// replacement after a check remains outside that observation.
///
/// The helper this replaces built `temp_dir()/upstroke-emit-<tag>-<pid>-<n>`
/// and created the run directories over whatever it found. `temp_dir()` is
/// shared and a pid is recycled, so that name is reachable by another holder,
/// and a fixture that pre-cleaned it deleted a tree it had no claim on. Nothing
/// here reclaims to make room: an occupied root and an undecidable one are both
/// refusals. `PR64-OWNERSHIP-001`.
///
/// # Shared, because two of these tests are two processes
///
/// `open_syncs_surviving_prefix_before_any_recovery_effect` and
/// `open_sync_failure_refuses_resumably_with_no_fold_derived_effect` drop the
/// first fixture and keep its paths — that drop is how they reach a *fresh
/// process's* view of one run. So a handle is an `Arc` over one [`OwnedTree`]:
/// cloning shares the tree and the **last** holder reclaims it. There is still
/// exactly one [`ScratchTreeOwnership`] per tree; the token is not `Clone`, and
/// only the `Arc` is.
#[derive(Clone)]
pub(super) struct Scratch {
    /// The one owner. `Arc::strong_count` is the holder count, and the tree
    /// outlives every handle.
    inner: Arc<OwnedTree>,
}

/// So every `paths.public`, `paths.events()` and `resume(&paths)` in these tests
/// reads exactly as it did before the guard existed.
impl Deref for Scratch {
    type Target = RunPaths;

    fn deref(&self) -> &RunPaths {
        self.inner
            .token
            .as_ref()
            .expect("a live fixture owns its token")
            .checked_path()
            .expect("the acquired tree is current before using its run paths");
        &self.inner.paths
    }
}

impl Scratch {
    /// A tree with the run directories created in it.
    pub(super) fn acquire(tag: &str) -> Self {
        let (scratch, created) = Self::acquire_hooked(tag, &mut NoHooks);
        created.expect("the run directories");
        scratch
    }

    /// [`acquire`](Self::acquire) with the creation observed, and its outcome
    /// handed back rather than unwrapped.
    fn acquire_hooked(tag: &str, hooks: &mut dyn RunDirHooks) -> (Self, Result<(), UpstrokeError>) {
        Self::acquire_under(&std::env::temp_dir(), tag, spend, hooks)
    }

    /// A tree whose reclaim refuses — the three cleanup-failure witnesses, and
    /// nothing else. Parented explicitly so those witnesses can nest it.
    fn acquire_refusing_reclaim(parent: &Path, tag: &str) -> Self {
        let (scratch, created) = Self::acquire_under(parent, tag, refuses, &mut NoHooks);
        created.expect("the run directories");
        scratch
    }

    /// The one acquisition path.
    ///
    /// **Ownership is taken before anything fallible runs.**
    /// `RunPaths::create_hooked` creates the public half and then the private
    /// one, so a refusal at the second leaves the first on disk — and a guard
    /// built from the *return value* of that call does not exist on the very
    /// path that leaks. Here the token is minted first, and the two statements
    /// between [`ScratchTree::disarm`] and the armed guard are infallible, so
    /// the tree is guarded again before the creation is even attempted.
    /// `PR64-CONSTRUCT-002`.
    fn acquire_under(
        parent: &Path,
        tag: &str,
        reclaim: Reclaim,
        hooks: &mut dyn RunDirHooks,
    ) -> (Self, Result<(), UpstrokeError>) {
        let tree = acquire(parent, tag)
            .unwrap_or_else(|refusal| panic!("a scratch tree under {parent:?}: {refusal:?}"));
        let root = tree.path().to_path_buf();
        let token = tree.disarm();
        let paths = RunPaths::with_private_root(&root, RUN_ID, &root);
        let scratch = Self {
            inner: Arc::new(OwnedTree {
                root,
                paths,
                token: Some(token),
                reclaim,
                parked: ParkedSlot::default(),
            }),
        };
        let created = scratch.create_hooked(hooks);
        (scratch, created)
    }

    /// The token's root: the whole tree, above both halves.
    fn root(&self) -> &Path {
        &self.inner.root
    }

    /// The slot a refused reclaim parks its returned token and reason in.
    fn parked(&self) -> ParkedSlot {
        Arc::clone(&self.inner.parked)
    }

    /// How many handles share this tree.
    fn holders(&self) -> usize {
        Arc::strong_count(&self.inner)
    }
}

/// Absence, proved rather than assumed.
///
/// `Path::exists` answers `false` for "not there" **and** for every error a
/// stat can return — a permission denial, an IO error, a Windows sharing
/// violation — so an absence assertion written on it reports a path as gone on
/// the evidence that the filesystem refused to answer. That is a leak spelled
/// as a reclaim. This is conjunct 12's predicate, reached through slice 1's
/// [`proves_absent`] so the two cannot drift: only `NotFound` is proof.
#[must_use]
pub(super) fn confirmed_absent(path: &Path) -> bool {
    proves_absent(path)
}

/// Presence, answered by the same stat rather than by a predicate that folds
/// every error into `false`.
///
/// The `is_dir` and `is_file` assertions in the emit tests keep their own
/// predicates deliberately: each claims a *shape*, and an error direction there
/// fails the assertion it is written under, which is the safe way round. Only
/// the absence direction had to move.
#[must_use]
pub(super) fn confirmed_present(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

/// A `RunDirHooks` double that refuses one site at `Before`, so the primitive
/// it guards never runs.
///
/// Local rather than armed on the shared [`HookHarness`] because
/// `RunDir.CreatePrivateDir` exposes no [`SubEffectPoint`] and `HookHarness::arm`
/// reaches only points — the shape `settle.rs` established. Refusing at
/// `Before` means the directory is never created, so the partial-creation
/// witness sees exactly the public half and nothing else.
struct RefuseSite(EffectSiteId);

impl RunDirHooks for RefuseSite {
    fn hook(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        if site == self.0 && phase == HookPhase::Before {
            Injection::Error
        } else {
            Injection::Proceed
        }
    }
}

// ---------------------------------------------------------------------------
// The scratch guard itself
//
// The emit test fixtures own a run-directory tree for the length of one test.
// These measure that ownership: that a root is taken rather than found, that a
// creation which fails part-way still leaves a guard over what it did create,
// that a failed reclaim is reported on the normal path and suppressed on the
// unwinding one, and that an absence claim is proof rather than a stat that
// declined to answer. The first two witnesses keep their test entry points
// in `tests.rs` so `rundir::scratch_tree` can select them by name.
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

pub(super) fn run_a_guard_reclaims_on_an_unwind_as_well_as_on_a_normal_return() {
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

pub(super) fn run_an_unwinding_reclaim_failure_reports_with_no_observer_on_the_slot() {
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
        Some(Report::Raised(message)),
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
/// turns every fixture drop on that host into a failed reclaim, which
/// `OwnedTree`'s `Drop` raises.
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
