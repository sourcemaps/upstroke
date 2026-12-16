//! P0–P8 — creating a schema-4 run, and the one deletion boundary.
//!
//! `decisions.workspace_candidates.run_creation`, verbatim on the order:
//!
//! > under the worktree lock a fresh run then proceeds in this order, **each
//! > step a registered site**: P0 create the public run directory
//! > (`RunDir.CreatePublicDir`); P1 publish the `.creating` marker atomically …
//! > P2 acquire `run.lock` (R17; the lock file is R21); P3 create the private
//! > half at the recorded locator … then publish the reciprocal owner record …
//! > **before any other private content** …, then the private skeleton
//! > directories; P4 run preflight through the resolved Runner as the
//! > `RunnerPreflight` — one non-slotted shell probe … and one slotted probe per
//! > recorded agent …; P5 write `plan.normalized.json` and open `events.jsonl`
//! > …; P5b publish the private commit record …; P6 append `run_started(4)` …
//! > durably …; P7 remove the marker …; P8 create the integration ref zero-old
//!
//! That is O04–O16, and this module is those clauses and nothing else. It
//! resolves nothing (that is [`super::prelock`]), censuses nothing, and runs no
//! loop.
//!
//! # The typestate
//!
//! Each prefix is a type in [`steps`]. Every one has private fields, derives no
//! `Clone`, `Copy` or `Default`, and has exactly one constructor, which takes
//! its predecessor **by value**. So P5b cannot be reached without P4 having
//! returned, and a witness cannot be duplicated to authorise a step twice. The
//! root of the chain is [`PreLockChecked`], which is itself unforgeable, so the
//! run id, the incarnation and the `RunnerPolicy` this sequence publishes are —
//! as a matter of type, not of review — the ones resolved before the worktree
//! lock.
//!
//! # The deletion boundary
//!
//! There is exactly one, it is the existence of `<private>/committed.json`, and
//! [`stat_after_error`] is the only place this module can delete anything. It
//! stats fail-closed, proves, and spends the proof token **in one call**, so no
//! proof value and no stat result ever crosses P5b in a local variable.
//!
//! Three consequences, each settled and each a separate test:
//!
//! * **At P3a the creator removes neither half.** ST-19: "P3a: the private
//!   directory exists without an owner record — unprovable — so **both halves
//!   are retained and reported** (content-free by ordering; deferred prune)".
//!   This needs no special case: `prove_private_half_ownership` already answers
//!   `Retained(OwnerRecordMissing)` for exactly that shape, and a `Retained`
//!   answer deletes nothing. Removing the public half instead — which an earlier
//!   draft did — would orphan the private one **permanently**, because the only
//!   production `read_dir` over a runs root is `rundir::run_dir_names` over
//!   `<repo>/.upstroke/runs` and the private half is reachable only through the
//!   marker inside the public husk.
//! * **The public half goes only if the private one went.** The same argument
//!   one step later: on the proven path the removal is ordered private-half
//!   first and public directory last, and `remove_public_husk` deletes
//!   `<public>/.creating` with it. So a `RunDir.RemovePrivateHusk` that returns
//!   `Err` short-circuits — removing the public half anyway would delete the
//!   private half's only locator on exactly the path where the private half may
//!   still be there. Retained, the pair is reachable in **all three** shapes a
//!   failed `remove_dir_all` can leave, which is what the short-circuit buys:
//!   the next census proves the pair and reclaims both if the private half
//!   survived intact; reclaims the public husk alone (`TargetAbsent`) if the
//!   whole private half went and the error came on the way out; and — the shape
//!   the arm exists for, an unwritable parent or a Windows handle on the
//!   directory itself — **retains the pair, reported**, when every child was
//!   removed and the directory was not, because the marker's target then exists
//!   with no `owner.json` in it and the proof answers `OwnerRecordMissing`. Two
//!   of the three converge by reclaiming and the third by reporting; none of
//!   them orphans anything, which is the property the short-circuit is for.
//! * **From the moment `committed.json` exists the creator deletes nothing**,
//!   including when `publish_commit_record` returned `Err` and a read-only stat
//!   shows the record present, and including when the stat cannot answer.
//! * **The creator uses the existing `PrivateHalfProof` constructor.** Every
//!   conjunct of `prove_private_half_ownership` passes for the creator at
//!   P3b–P5 — it published both records itself, one incarnation ago — so a
//!   second constructor would buy nothing and would cost the field privacy six
//!   compile-fail fixtures rest on.
//!
//! # The execution root (R18)
//!
//! `resource_accounting[R18]` accounts for a root only through its run, so
//! this module creates one only once its run is located and authenticated:
//! **P3c**, after the marker (P1) and the owner record (P3b), before P4. The
//! path is admitted before P0, so a directory already there when this
//! invocation began never gets a husk, and P3c **claims** the root with an
//! exclusive create of its leaf (`workspace_manager::FreshExecutionRoot`), so
//! one that appeared since — empty scaffolding included — is refused, never
//! adopted, and left alone.
//!
//! Before P5b, cleanup **settles a root this creator claimed before it deletes
//! either half** ([`settle_unpublished_root`]), and deletes neither when it
//! cannot ([`Disposition::ExecutionRootRetained`]). Only this creator removes
//! such a root, and only one its own exclusive create made. The census does
//! not — a husk's proof authenticates its two halves, not who made a directory
//! at its root's path, so a census keeps a husk whose root path is occupied as
//! that root's locator (PR12-INV7, repair14). From P5b on, the root is the
//! committed run's, and nothing here deletes it.
//!
//! # The boundary's scope, stated
//!
//! The boundary is a rule about **run-lifecycle paths** — every path in this
//! module, and every path a census takes: nothing that reaches a run directory
//! *as a run directory* deletes a private half once `committed.json` exists.
//! That is the scope the sentence has always had; it is written down here
//! because the test build now carries the one thing outside it.
//!
//! `rundir::scratch_tree` reclaims a tree a **test** minted. Its token binds a
//! root that did not exist before the token did — `acquire` creates it with a
//! non-recursive exclusive create and refuses an occupied or undecidable one —
//! so nothing beneath that root predates the token, and a `committed.json`
//! found there is a fixture the holder published rather than a run's boundary.
//! It is on none of the paths above: the module is `#[cfg(test)]`, it takes no
//! `RunDirSite` and adds no row to `effect_sites.json`, it cannot mint or
//! weaken a `PrivateHalfProof`, and it has no way to reach
//! `remove_private_husk`. Conjunct 12 is unmoved and still fail-closed: the
//! witness in `rundir::tests` named for a scratch tree holding a committed
//! record shows one directory answered by both authorities — the proof retains
//! it as `PossiblyCommitted`, and the scratch token reclaims it.
//! `decisions/2026-08-30-test-scratch-tree-ownership.md` is the record, and
//! states the completeness rule in its two-token form.
//!
//! # `RunPaths::create_hooked` is not used here
//!
//! It creates the five private skeleton directories **before** the owner
//! record. O08 is "owner record before any other private content and before any
//! probe", so using it would put five directories on the wrong side of the
//! record and make the P3a residue five directories rather than an empty one.
//! Its only production caller is the legacy coordinator.

use std::path::{Path, PathBuf};

use crate::error::UpstrokeError;
use crate::events::log::{EventLog, TopologyLine, establish_stable_prefix, first_line_digest};
use crate::rundir::{
    CommitRecord, CreatingMarker, MARKER_STAGED, OWNER_RECORD_STAGED, OwnerRecord, RepoKey,
    RunLock, RunPaths, create_private_dir, create_private_skeleton, create_public_dir,
    publish_commit_record, publish_marker, publish_owner_record, remove_marker,
    stage_commit_record, stage_marker, stage_owner_record, write_plan,
};
use crate::runner::Runner;
use crate::topology::effects::EventSite;
use crate::topology::events::{RunStarted4, TopologyEvent, TopologyEventBody};
use crate::topology::fold::{FrozenInputs, TopologyDelta, TopologyFold};
use crate::workspace_manager::FreshRootFailure;

use super::identity::PreflightIdentities;
use super::prelock::PreLockChecked;
use super::seams::{TimeSource, TopologyHooks};

pub use steps::Started;

// ---------------------------------------------------------------------------
// The execution root (R18), and the one rule that settles it
// ---------------------------------------------------------------------------

mod root;
pub use self::root::{RootCreation, UnpublishedRoot};
#[allow(unused_imports)]
pub use self::root::{RootSettled, settle_unpublished_root};

// ---------------------------------------------------------------------------
// The two seams P4 and P8 need
// ---------------------------------------------------------------------------

mod seams;
#[allow(unused_imports)]
pub use self::seams::{AgentProbe, ShellProbe};
pub use self::seams::{IntegrationRefs, ProbePair, Probes, RunnerProbes};

// ---------------------------------------------------------------------------
// The prefixes, as types
// ---------------------------------------------------------------------------

/// Which prefix the sequence reached.
///
/// T-RUNSTART's own names, so a report, a kill test and a ledger row can all
/// cite the same coordinate. `P1Staged` and `P3aStaged` are separate because the
/// census classifies them separately: a directory holding only `.creating.tmp`
/// is reclaimable, and a private half holding only `owner.json.tmp` is retained
/// **and is not content-free**.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Prefix {
    /// Before anything: `RunDir.CreatePublicDir` itself failed.
    Nothing,
    /// P0: the public run directory, bare.
    P0,
    /// P1a: `.creating.tmp` staged.
    P1Staged,
    /// P1b: `.creating` published.
    P1,
    /// P2: `run.lock` held.
    P2,
    /// P3a: the private directory, no owner record.
    P3a,
    /// P3a with `owner.json.tmp` staged. Retained, and **not** content-free.
    P3aStaged,
    /// P3b: the owner record published, then the private skeleton.
    P3b,
    /// P3c: the execution root (R18) claimed by this creator's exclusive
    /// create, under the marker that locates the run and the owner record that
    /// authenticates it, and the run's case policy observed at the root.
    P3c,
    /// P4: the `RunnerPreflight` certified.
    P4,
    /// P5: the plan written and the log open, with no committed first line.
    P5,
    /// P5b: `committed.json` published. **The deletion boundary.**
    P5b,
    /// P6: `run_started(4)` durable.
    P6,
    /// P7: the marker removed.
    P7,
    /// P8: the integration ref created.
    P8,
}

impl Prefix {
    /// Every prefix, in order.
    pub const ALL: &'static [Self] = &[
        Self::Nothing,
        Self::P0,
        Self::P1Staged,
        Self::P1,
        Self::P2,
        Self::P3a,
        Self::P3aStaged,
        Self::P3b,
        Self::P3c,
        Self::P4,
        Self::P5,
        Self::P5b,
        Self::P6,
        Self::P7,
        Self::P8,
    ];

    /// The prefix's name, as T-RUNSTART writes it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Nothing => "before P0",
            Self::P0 => "P0",
            Self::P1Staged => "P1a",
            Self::P1 => "P1",
            Self::P2 => "P2",
            Self::P3a => "P3a",
            Self::P3aStaged => "P3a (staged)",
            Self::P3b => "P3b",
            Self::P3c => "P3c",
            Self::P4 => "P4",
            Self::P5 => "P5",
            Self::P5b => "P5b",
            Self::P6 => "P6",
            Self::P7 => "P7",
            Self::P8 => "P8",
        }
    }

    /// Whether the commit record exists at this prefix **by ordering**.
    ///
    /// Never consulted in place of the stat — the stat is the authority, because
    /// a `PublishCommitRecord` error is the same value on both sides of the
    /// rename. This is the ordering claim beside it, so "the creator deletes
    /// nothing from P5b on" is checkable as a property of the sequence rather
    /// than of one code path.
    #[must_use]
    pub fn is_past_the_deletion_boundary(self) -> bool {
        self >= Self::P5b
    }
}

/// A creation that stopped **before** the commit record existed, with
/// everything cleanup needs and nothing it does not.
///
/// It carries no proof and no stat result: [`stat_after_error`] computes both,
/// consecutively, in one call.
///
/// Always handed about boxed. It is the cold arm of seven `Result`s whose `Ok`
/// arm is a witness the sequence carries forward, and `clippy::result_large_err`
/// is right that a 256-byte failure value should not widen every one of them.
#[derive(Debug)]
struct Aborted {
    reached: Prefix,
    paths: RunPaths,
    /// The run lock, when one was taken, so cleanup can release it **through
    /// the funnel** before removing the directory it lives in.
    lock: Option<RunLock>,
    repo_key: RepoKey,
    private_root: PathBuf,
    run_id: String,
    /// Whether this creator owns an execution root that cleanup must settle.
    root: RootClaim,
    error: UpstrokeError,
}

/// What this creator knows of the execution root when it stops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RootClaim {
    /// P3c was not reached: this creator made no root.
    NotCreated,
    /// P3c's exclusive create of the root succeeded, whatever failed after it:
    /// this creator owns the root, whole or in part, and cleanup settles it
    /// before either half.
    Owned,
    /// P3c's claim failed before the root was made — something was already
    /// at the path, or a refusal came first: never this creator's, and nothing
    /// at the path is touched.
    NotOurs,
}

mod steps;
use steps::{
    CommitRecordPublished, ExecutionRootCreated, LogOpened, MarkerPublished, MarkerRemoved,
    OwnerRecordPublished, PrivateDirCreated, ProbesCertified, PublicDirCreated, RunLockHeld,
    RunStartedDurable,
};

// ---------------------------------------------------------------------------
// What a stopped creation left behind
// ---------------------------------------------------------------------------

mod cleanup;
use self::cleanup::stat_after_error;
pub use self::cleanup::{Disposition, Refused};

// ---------------------------------------------------------------------------
// The request
// ---------------------------------------------------------------------------

/// Everything P0–P8 needs that the pre-lock checks did not establish.
pub struct Request<'a> {
    /// The repository whose `.upstroke/runs` the public half goes in.
    pub repo_root: &'a Path,
    /// This repository's key, as the marker and both private records carry it.
    pub repo_key: RepoKey,
    /// The exact `plan.normalized.json` bytes P5 writes.
    pub normalized_plan: &'a [u8],
    /// What the fold is derived against — and what the append-error protocol's
    /// checked replay replays the surviving prefix through.
    pub inputs: FrozenInputs,
    /// The record P6 appends. Six fields are **stamped** from the witnesses:
    /// see [`create_run`].
    pub record: RunStarted4,
    /// The execution root P3c creates, and cleanup settles before either half
    /// while the run has not committed.
    pub root: &'a dyn RootCreation,
    /// The agents P4 probes, in the order they are recorded.
    pub agents: &'a [String],
    /// P4's `RunnerPreflight`.
    pub probes: &'a dyn Probes,
    /// P8's ref funnel.
    pub refs: &'a dyn IntegrationRefs,
    /// Where `run_started`'s timestamp comes from.
    pub clock: &'a dyn TimeSource,
    /// The run's runner — host or container, whichever P0's policy resolved to.
    ///
    /// Held here rather than on the probes, because the *capability* a probe
    /// registers through is built from this and [`Self::pair`] together, by P4,
    /// and a probes implementation that also held a runner could assemble a
    /// second boundary.
    pub runner: &'a dyn Runner,
    /// R4's ledger with R3's slot table in it — **the only pair**, and the thing
    /// each probe's boundary is built from.
    ///
    /// They were two fields here beside a `&dyn Probes` that carried another
    /// pair, then accessors on the trait, and each phrasing claimed a guarantee
    /// the shape could not give. What P4 hands a probe now is a
    /// [`ShellProbe`] or an [`AgentProbe`] built from this value, and the
    /// closing balance asks this same value whether everything settled — so the
    /// pair the probes registered into and the pair the refusal reports on are
    /// one binding rather than two fields that happen to agree.
    pub pair: ProbePair<'a>,
}

// ---------------------------------------------------------------------------
// P0–P8
// ---------------------------------------------------------------------------

/// Create a schema-4 run: P0 through P8, under a worktree lock the caller holds.
///
/// The caller must hold `Lock.AcquireWorktree` and must have censused (O02,
/// O03); `startup.rs` owns both and this module takes neither, so "the census
/// precedes creation" stays a fact about the call site rather than something two
/// modules could each believe the other did.
///
/// **Six fields of `request.record` are stamped from the witnesses**: `run_id`,
/// `incarnation`, `runner`, `private_dir`, `probed_agents` and
/// `path_policy.case_fold`. Not checked — stamped. INV-23 requires
/// `run_started(4).runner` to be the policy "resolved once by read-only
/// inspection **before the worktree lock**", and a check would leave a caller
/// able to pass a policy that disagrees and get a refusal *after* P0–P5 had run;
/// taking the value from the witness makes the disagreement inexpressible. The
/// case policy is the same argument one step later: it is observed at the
/// execution root P3c creates, which does not exist when the caller builds the
/// record, so what the caller passed there is never what is committed.
///
/// **P3c, the execution root (R18).** Claimed after the marker that locates
/// this run (P1) and the owner record that authenticates it (P3b), and before
/// P4, so a creator claims a root only once both are published. Cleanup before
/// P5b settles a root this creator owns **before** it deletes either half
/// ([`stat_after_error`]); a root it cannot settle keeps them.
///
/// # Errors
///
/// [`Refused`], which names the prefix reached, what is on disk now, and why. It
/// is never `Ok` with a partially created run: every failure path either cleans
/// up under the deletion boundary or reports what it retained.
pub fn create_run(
    checked: PreLockChecked,
    mut request: Request<'_>,
    hooks: &mut dyn TopologyHooks,
    warnings: &mut Vec<String>,
) -> Result<Started, Refused> {
    /// Every step before P5b returns its residue rather than its error: the
    /// cleanup decision is the same for all of them and is made in one place.
    macro_rules! before_the_boundary {
        ($step:expr) => {
            match $step {
                Ok(reached) => reached,
                Err(mut aborted) => {
                    let disposition = stat_after_error(&mut aborted, request.root, hooks);
                    return Err(Refused {
                        reached: aborted.reached,
                        disposition: Box::new(disposition),
                        error: Box::new(aborted.error),
                        run_id: aborted.run_id,
                    });
                }
            }
        };
    }

    if let Err(error) = admit_execution_root(request.root) {
        return Err(Refused {
            reached: Prefix::Nothing,
            disposition: Box::new(Disposition::NothingCreated),
            error: Box::new(error),
            run_id: checked.run_id().to_owned(),
        });
    }
    let p0 = before_the_boundary!(p0_create_public_dir(checked, &request, hooks));
    let p1 = before_the_boundary!(p1_publish_marker(p0, hooks));
    let p2 = before_the_boundary!(p2_acquire_run_lock(p1, hooks));
    let p3a = before_the_boundary!(p3a_create_private_dir(p2, hooks));
    let p3b = before_the_boundary!(p3b_publish_owner_record(p3a, hooks));
    let p3c = before_the_boundary!(p3c_create_execution_root(p3b, &request, hooks, warnings));
    let p4 = before_the_boundary!(p4_run_preflight(p3c, &mut request, hooks));
    let p5 = before_the_boundary!(p5_write_plan_and_open_log(p4, &request, hooks, warnings));
    let (p5b, fold, delta) = before_the_boundary!(p5b_publish_commit_record(p5, &request, hooks));

    // From here the creator deletes nothing, whatever fails.
    let p6 = p6_append_run_started(p5b, fold, delta, &request, hooks, warnings)?;
    let p7 = p7_remove_marker(p6, hooks)?;
    p8_create_integration_ref(p7, hooks, request.refs)
}

/// P0 — `RunDir.CreatePublicDir`. The directory is **bare**: T-RUNSTART's own
/// word, and the census's reclaim of a bare directory depends on it.
fn p0_create_public_dir(
    checked: PreLockChecked,
    request: &Request<'_>,
    hooks: &mut dyn TopologyHooks,
) -> Result<PublicDirCreated, Box<Aborted>> {
    let paths = RunPaths::from_parts(
        crate::rundir::public_dir(request.repo_root, checked.run_id()),
        checked.private_dir(),
    );
    let created = create_public_dir(&paths.public, hooks.rundir());
    let p0 = PublicDirCreated::new(checked, paths, request.repo_key.clone());
    match created {
        Ok(()) => Ok(p0),
        Err(error) => Err(p0.abort(Prefix::Nothing, error)),
    }
}

/// P1 — `RunDir.StageMarker` then `RunDir.PublishMarker`: write `.creating.tmp`,
/// fsync, rename, fsync the directory.
fn p1_publish_marker(
    p0: PublicDirCreated,
    hooks: &mut dyn TopologyHooks,
) -> Result<MarkerPublished, Box<Aborted>> {
    let facts = p0.facts();
    let public = facts.paths().public.clone();
    let marker = CreatingMarker {
        run_id: facts.checked().run_id().to_owned(),
        repo_key: facts.repo_key().as_str().to_owned(),
        private_dir: facts.checked().private_dir().to_string_lossy().into_owned(),
        incarnation: facts.checked().incarnation().0.clone(),
        pid: facts.checked().pid(),
        runner_policy_sha256: facts.checked().runner_policy_sha256().to_owned(),
    };
    if let Err(error) = stage_marker(&public, &marker, hooks.rundir()) {
        let reached = if staged(&public.join(MARKER_STAGED)) {
            Prefix::P1Staged
        } else {
            Prefix::P0
        };
        return Err(p0.abort(reached, error));
    }
    if let Err(error) = publish_marker(&public, hooks.rundir()) {
        return Err(p0.abort(Prefix::P1Staged, error));
    }
    Ok(MarkerPublished::new(p0))
}

/// P2 — `Lock.AcquireRun` (R17) on `<public>/run.lock` (R21).
fn p2_acquire_run_lock(
    p1: MarkerPublished,
    hooks: &mut dyn TopologyHooks,
) -> Result<RunLockHeld, Box<Aborted>> {
    let public = p1.facts().paths().public.clone();
    match RunLock::acquire_hooked(&public, hooks.rundir()) {
        Ok(lock) => Ok(RunLockHeld::new(p1, lock)),
        Err(error) => Err(p1.abort(Prefix::P1, error)),
    }
}

/// P3a — `RunDir.CreatePrivateDir` at the **recorded** locator.
fn p3a_create_private_dir(
    p2: RunLockHeld,
    hooks: &mut dyn TopologyHooks,
) -> Result<PrivateDirCreated, Box<Aborted>> {
    let private = p2.facts().paths().private.clone();
    if let Err(error) = create_private_dir(&private, hooks.rundir()) {
        return Err(p2.abort(Prefix::P2, error));
    }
    Ok(PrivateDirCreated::new(p2))
}

/// P3b — the reciprocal owner record, **before any other private content**, then
/// the private skeleton.
fn p3b_publish_owner_record(
    p3a: PrivateDirCreated,
    hooks: &mut dyn TopologyHooks,
) -> Result<OwnerRecordPublished, Box<Aborted>> {
    let facts = p3a.facts();
    let public = facts.paths().public.clone();
    let private = facts.paths().private.clone();
    let owner = OwnerRecord {
        run_id: facts.checked().run_id().to_owned(),
        repo_key: facts.repo_key().as_str().to_owned(),
        // The proof compares this against `canonicalize(<public>)`, so it is
        // taken the same way rather than assembled from the repo root.
        public_dir: canonical_string(&public),
        incarnation: facts.checked().incarnation().0.clone(),
        // The full policy, not its digest: the marker carries the digest and the
        // proof compares the two.
        runner: facts.checked().runner_policy().clone(),
    };
    if let Err(error) = stage_owner_record(&private, &owner, hooks.rundir()) {
        let reached = if staged(&private.join(OWNER_RECORD_STAGED)) {
            Prefix::P3aStaged
        } else {
            Prefix::P3a
        };
        return Err(p3a.abort(reached, error));
    }
    if let Err(error) = publish_owner_record(&private, hooks.rundir()) {
        return Err(p3a.abort(Prefix::P3aStaged, error));
    }
    if let Err(error) = create_private_skeleton(&private, hooks.rundir()) {
        return Err(p3a.abort(Prefix::P3b, error));
    }
    Ok(OwnerRecordPublished::new(p3a, owner))
}

/// P3c — `Worktree.CreateExecutionRoot`, under the marker that locates this run
/// and the owner record that authenticates it.
///
/// The root is **claimed**, not checked and then made: the create site makes
/// it with one exclusive create of the leaf, so a root that appeared at the
/// path since the admission before P0 ([`admit_execution_root`]) — empty
/// scaffolding included — is refused rather than adopted, and nothing at it is
/// touched ([`RootClaim::NotOurs`]). A claim that succeeded is carried into
/// every later abort, the create site's own later failures (a scaffolding
/// directory, the barrier, the after-phase hook) included, so cleanup settles
/// exactly the root this creator made ([`RootClaim::Owned`]).
///
/// The case policy is observed at the root just made, never at an ancestor:
/// the witness carries it to P5b, which stamps it into the record.
fn p3c_create_execution_root(
    p3b: OwnerRecordPublished,
    request: &Request<'_>,
    hooks: &mut dyn TopologyHooks,
    warnings: &mut Vec<String>,
) -> Result<ExecutionRootCreated, Box<Aborted>> {
    match request.root.create(hooks.effects()) {
        Ok(()) => {}
        Err(FreshRootFailure::Unclaimed(error)) => {
            return Err(p3b.abort(Prefix::P3b, RootClaim::NotOurs, error));
        }
        Err(FreshRootFailure::Claimed(error)) => {
            return Err(p3b.abort(Prefix::P3b, RootClaim::Owned, error));
        }
    }
    let case_fold = request.root.case_fold(warnings);
    Ok(ExecutionRootCreated::new(p3b, case_fold))
}

/// `Ok` when nothing is at the execution root's path, read with
/// `symlink_metadata` and never followed: the admission before P0, so a path
/// already occupied when this invocation begins never gets a husk that could
/// lead a census to it. It decides nothing about ownership; P3c's exclusive
/// claim does.
fn admit_execution_root<R: UnpublishedRoot + ?Sized>(root: &R) -> Result<(), UpstrokeError> {
    let path = root.path();
    match std::fs::symlink_metadata(path) {
        Err(absent) if absent.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Ok(_) => Err(UpstrokeError::Refused {
            message: format!(
                "the execution root {} already exists, and a fresh run creates its own: nothing \
                 there was made by this run, so nothing there is touched",
                path.display()
            ),
        }),
        Err(source) => Err(UpstrokeError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

/// Whether a probe executed through the pair creation granted it.
///
/// INV-23 requires each probe to be "a registered invocation **through the
/// run's Runner**", and the only thing this module can observe about a probe is
/// what reached the grant. An unmoved count means the probe ran somewhere else
/// or ran nothing; both are the same refusal, because both leave the run
/// uncertified and its closing balance vacuous.
fn used_the_grant(before: usize, after: usize, what: &str) -> Result<(), UpstrokeError> {
    if after > before {
        return Ok(());
    }
    Err(UpstrokeError::Refused {
        message: format!(
            "pre-flight: {what} returned success and registered nothing into the invocation \
             ledger and slot pair this run granted it. INV-23 requires each probe to be a \
             registered invocation through the run's Runner, so a probe that executed \
             elsewhere — or not at all — certifies nothing about the boundary this run will \
             spawn into"
        ),
    })
}

/// P4 — the `RunnerPreflight`: **the shell probe, then one probe per recorded
/// agent**, each a registered invocation.
///
/// The order is INV-23's and is not incidental: the shell is what every gate and
/// every agent process is executed *through*, so a machine whose shell does not
/// run `exit 0` cannot certify anything about a CLI, and asking anyway would
/// spend a slot and a container to learn nothing.
fn p4_run_preflight(
    p3c: ExecutionRootCreated,
    request: &mut Request<'_>,
    hooks: &mut dyn TopologyHooks,
) -> Result<ProbesCertified, Box<Aborted>> {
    let _ = hooks;
    let _cleanup_scope = p3c.cleanup_scope();
    let expected = p3c.facts().checked().runner_policy_sha256().to_owned();

    if request.probes.policy_digest() != expected {
        let recorded = crate::runner::policy::runner_policy_sha256(&p3c.owner().runner);
        return Err(p3c.abort(
            Prefix::P3c,
            UpstrokeError::Refused {
                message: format!(
                    "the pre-flight probes execute under `{}`, and this run's recorded \
                     `RunnerPolicy` digests to `{expected}` (the owner record's own runner \
                     digests to `{recorded}`). INV-23 records the policy in the marker (P1) and \
                     in the owner record (P3b) before the first probe, and every container intent \
                     carries that digest — a probe under another boundary would own containers \
                     the owner record does not describe",
                    request.probes.policy_digest()
                ),
            },
        ));
    }

    // The shell probe: non-slotted, and the identity says so rather than a
    // comment — `is_slotted` is a total function of the id and answers `false`
    // for `ProbeTarget::Shell`.
    let shell_id = match PreflightIdentities::shell(0) {
        Ok(id) => id,
        Err(error) => return Err(p3c.abort(Prefix::P3c, error)),
    };
    // Same boundary as the agent probes below: the shell probe's own request
    // registers itself through `Registering`, so there is nothing to settle
    // here. The identity is still built here because the *ordinal* is this
    // module's — `recovery_order` (c) puts the shell probe first.
    // **The capability is built here, from the pair this module owns, and its
    // use is checked.** A probe is handed the boundary rather than its
    // ingredients — but handing it in cannot make an implementation call it, so
    // the grant is measured across the call. A probe that returns `Ok` without
    // registering anything into the pair executed somewhere this run does not
    // account, and a pre-flight that certifies it publishes a run whose closing
    // balance is clean because nothing ever used the pair it reads.
    //
    // The shell's boundary carries no slots: INV-23's non-slotted probe is this
    // one.
    let shell_through = request.pair.shell_probe(request.runner);
    let before = request.pair.accounted();
    if let Err(error) = request.probes.shell(shell_id.clone(), &shell_through) {
        return Err(p3c.abort(Prefix::P3c, error));
    }
    if let Err(error) = used_the_grant(before, request.pair.accounted(), "the shell probe") {
        return Err(p3c.abort(Prefix::P3c, error));
    }

    // **No outer registration around the adapter call.** This wrapped one
    // `probe(agent, 0)` identity, with one slot pair, around the *whole* of
    // `probes.agent(...)` — and an adapter runs a process per request. A current
    // Codex probe runs ten: version, two help probes, six strict-config probes
    // and the model catalog. Only ordinal 0 reached the ledger, so a failure at
    // ordinal 1 was recorded as **ordinal 0 cancelled**: the ledger named the
    // process that succeeded and held no record of the one that failed. The
    // `bf927f3` review's third P1.
    //
    // Registration now happens where the process is built, in
    // `preflight::Registering`, which `RunnerProbes` wraps its runner in — the
    // same boundary resume has used since it was written, and whose own doc says
    // "one place, so that 'each a registered invocation' is true of a process an
    // adapter built as much as of one this module built". This module was the
    // other place.
    // One capability per agent, and one grant check per agent: a single check
    // over the whole loop would be satisfied by the first agent that ran and
    // would certify every substituted probe behind it.
    let mut probed = Vec::with_capacity(request.agents.len());
    for agent in request.agents {
        let agent_through = request.pair.agent_probe(request.runner);
        let before = request.pair.accounted();
        if let Err(error) = request.probes.agent(agent, &agent_through) {
            return Err(p3c.abort(Prefix::P3c, error));
        }
        if let Err(error) = used_the_grant(
            before,
            request.pair.accounted(),
            &format!("the probe of agent `{agent}`"),
        ) {
            return Err(p3c.abort(Prefix::P3c, error));
        }
        probed.push(agent.clone());
    }
    Ok(ProbesCertified::new(p3c, probed))
}

/// P5 — `RunDir.WritePlan`, then `Event.OpenLog` (create, fsync the directory).
///
/// The log is left with **no committed first line**, which is the whole of what
/// makes P5 a distinguishable prefix: `rundir::classify_run_dir` reads exactly
/// that and calls the directory a Husk.
fn p5_write_plan_and_open_log(
    p4: ProbesCertified,
    request: &Request<'_>,
    hooks: &mut dyn TopologyHooks,
    warnings: &mut Vec<String>,
) -> Result<LogOpened, Box<Aborted>> {
    let public = p4.facts().paths().public.clone();
    if let Err(error) = write_plan(&public, request.normalized_plan, hooks.rundir()) {
        return Err(p4.abort(Prefix::P4, error));
    }
    let events = p4.facts().paths().events();
    match EventLog::open_hooked(EventSite::OpenLog, &events, warnings, hooks.events()) {
        Ok(log) => Ok(LogOpened::new(p4, log)),
        Err(error) => Err(p4.abort(Prefix::P4, error)),
    }
}

/// P5b — the private commit record. **The deletion boundary.**
///
/// `run_started_sha256` is "the digest of the exact `run_started` line bytes
/// **about to be appended**", so the event is built, round-tripped and checked
/// against the fold *before* this record is published: `emit`'s "build event →
/// serialize → round-trip → `plan_transition` → append the exact bytes", and "a
/// `FoldError` aborts before any write". A record published before the
/// transition check would put a run past the deletion boundary on the strength
/// of an event the fold would have refused.
fn p5b_publish_commit_record(
    p5: LogOpened,
    request: &Request<'_>,
    hooks: &mut dyn TopologyHooks,
) -> Result<(CommitRecordPublished, TopologyFold, TopologyDelta), Box<Aborted>> {
    let facts = p5.facts();
    let public = facts.paths().public.clone();
    let private = facts.paths().private.clone();
    let events = facts.paths().events();

    // Stamp the five fields the witnesses own.
    let mut stamped = request.record.clone();
    stamped.run_id = facts.checked().run_id().to_owned();
    stamped.incarnation = facts.checked().incarnation().clone();
    stamped.runner = facts.checked().runner_policy().clone();
    stamped.private_dir = private.to_string_lossy().into_owned();
    stamped.probed_agents = p5.probed().to_vec();
    stamped.path_policy.case_fold = p5.case_fold();

    let event = TopologyEvent {
        ts: request.clock.now_rfc3339(),
        body: TopologyEventBody::RunStarted {
            data: Box::new(stamped.clone()),
        },
    };
    let (line, written) = match TopologyLine::round_trip(&event) {
        Ok(pair) => pair,
        Err(error) => return Err(p5.abort(Prefix::P5, error)),
    };
    let fold = TopologyFold::new(request.inputs.clone());
    let delta = match fold.plan_transition(&written) {
        Ok(delta) => delta,
        Err(error) => {
            return Err(p5.abort(
                Prefix::P5,
                UpstrokeError::EventLog {
                    path: events,
                    message: format!(
                        "the fold refuses this run's own `run_started(4)`, so nothing was written \
                         and the run never crossed the deletion boundary: {error}"
                    ),
                },
            ));
        }
    };

    let Some(run_started_sha256) = first_line_digest(line.committed_bytes()) else {
        return Err(p5.abort(
            Prefix::P5,
            UpstrokeError::EventLog {
                path: events,
                message: "the round-tripped `run_started` line carries no commit marker".to_owned(),
            },
        ));
    };
    let commit = CommitRecord {
        run_id: facts.checked().run_id().to_owned(),
        repo_key: facts.repo_key().as_str().to_owned(),
        public_dir: canonical_string(&public),
        incarnation: facts.checked().incarnation().0.clone(),
        run_started_sha256,
    };
    if let Err(error) = stage_commit_record(&private, &commit, hooks.rundir()) {
        return Err(p5.abort(Prefix::P5, error));
    }
    if let Err(error) = publish_commit_record(&private, hooks.rundir()) {
        // The one place the prefix is not enough to decide: the funnel's
        // error-return mode returns `Err` *after* performing the rename, so this
        // error is the same value whether or not the record landed.
        // `stat_after_error` asks the filesystem, fail-closed.
        return Err(p5.abort(Prefix::P5, error));
    }
    Ok((
        CommitRecordPublished::new(p5, commit, line, stamped),
        fold,
        delta,
    ))
}

/// P6 — `Event.AppendFirst`: `run_started(4)`, written and synced.
///
/// On an error the **append-error protocol** runs and this function deletes
/// nothing: no `apply_delta`, no retry, no report from the in-memory fold, no
/// cleanup. The fold is poisoned explicitly, the poisoned handle is dropped, the
/// log is reopened through `Event.OpenLog` (which truncates a torn first line),
/// and the stable-prefix barrier decides which of the three answers the operator
/// is given.
fn p6_append_run_started(
    mut p5b: CommitRecordPublished,
    mut fold: TopologyFold,
    delta: TopologyDelta,
    request: &Request<'_>,
    hooks: &mut dyn TopologyHooks,
    warnings: &mut Vec<String>,
) -> Result<RunStartedDurable, Refused> {
    let line = p5b.line().clone();
    let expected = p5b.record().run_started_sha256.clone();
    let events = p5b.facts().paths().events();
    let private = p5b.facts().paths().private.clone();
    let run_id = p5b.facts().checked().run_id().to_owned();

    let appended =
        p5b.log_mut()
            .append_topology_hooked(EventSite::AppendFirst, &line, hooks.events());

    match appended {
        Ok(()) => {
            // Only now: `apply_delta` runs after the funnel returned `Ok`.
            let event = delta.event().clone();
            fold.apply_delta(delta);
            Ok(RunStartedDurable::new(p5b, fold, event))
        }
        Err(error) => {
            // (a) No `apply_delta`, and the fold is poisoned **explicitly**
            //     rather than by being dropped: `emit` says "the in-memory fold
            //     is marked poisoned (every later transition attempt in this
            //     process is refused)".
            drop(delta);
            fold.poison();
            // (b) Nothing is cancelled because nothing is in flight: P4's probes
            //     were all settled, which is why the ledger balances here. The
            //     claim is asserted rather than assumed.
            //
            //     **Both halves, since 2026-08-27.** P4 used to acquire and
            //     release each probe's slot pair itself, so "every pair
            //     released" was visible in this module's own code. Registration
            //     moved to `preflight::Registering`, where the process is built,
            //     and the R4 half moved with it — so the claim is now checked
            //     here rather than being implied by calls that are no longer in
            //     view. A held pair at this point means a probe took a slot and
            //     did not give it back.
            //     **Asked of the pair itself.** It used to read two fields of
            //     the `Request` and conjoin them here, which was the same two
            //     values but not the same *binding*: nothing tied the halves P4
            //     built its capabilities from to the halves this reads.
            //     `ProbePair` is the grant, `ProbePair::shell_probe` and
            //     `ProbePair::agent_probe` are the only ways to register into
            //     it, and `ProbePair::balances` is this question asked of it —
            //     one value, three uses.
            let balanced = request.pair.balances();
            // (c) The handle is dropped, unretried, and the log reopened.
            let (facts, lock, log, _record) = p5b.into_parts();
            drop(log);

            let disposition = append_error_protocol(
                &events,
                &private,
                &expected,
                request.inputs.clone(),
                warnings,
                hooks,
            );
            // Nothing is deleted on this path, so the lock is out of nothing's
            // way; it goes back on the ordinary drop.
            drop(lock);
            drop(facts);

            Err(Refused {
                reached: Prefix::P5b,
                disposition: Box::new(disposition),
                error: Box::new(UpstrokeError::EventLog {
                    path: events,
                    message: format!(
                        "`run_started` returned an error from the append funnel, so its outcome \
                         is unknown and it is never retried{}: {error}",
                        if balanced {
                            ""
                        } else {
                            " (and this process still holds a registered invocation, which a \
                             fresh run's P6 never should)"
                        }
                    ),
                }),
                run_id,
            })
        }
    }
}

/// The append-error protocol's three answers.
///
/// `coordinator_integration.append_error_protocol`: reopen through
/// `Event.OpenLog` (torn-tail normalization), establish the stable-prefix
/// barrier — the surviving prefix successfully synced, reread stable, and
/// checked-replayed from those same bytes — and end reporting the run as
/// committed, as a retained possibly committed husk, or as undetermined.
///
/// The commit record's digest is compared **here** rather than handed to
/// `establish_stable_prefix` as its `committed_first_line_sha256` argument: that
/// argument makes an absent first line a *barrier failure*, and an absent first
/// line is one of the three answers this protocol has to be able to give.
fn append_error_protocol(
    events: &Path,
    private: &Path,
    expected: &str,
    inputs: FrozenInputs,
    warnings: &mut Vec<String>,
    hooks: &mut dyn TopologyHooks,
) -> Disposition {
    let prefix = match establish_stable_prefix(events, inputs, None, warnings, hooks.events()) {
        Ok(prefix) => prefix,
        Err(barrier) => {
            return Disposition::Undetermined {
                step: Some(barrier.step),
                detail: barrier.to_string(),
            };
        }
    };
    match first_line_digest(prefix.bytes()) {
        // P7 has not run, so `.creating` is still there for the resume to
        // repair.
        Some(actual) if actual == expected => Disposition::Committed { stale_marker: true },
        None => Disposition::RetainedPossiblyCommittedHusk {
            locator: private.to_path_buf(),
        },
        Some(actual) => Disposition::Undetermined {
            step: None,
            detail: format!(
                "the proven prefix's committed first line digests {actual}, and the private \
                 commit record says {expected}: this log's first line is not the one this process \
                 was appending"
            ),
        },
    }
}

/// P7 — `RunDir.RemoveMarker`, once `run_started` is durable.
fn p7_remove_marker(
    p6: RunStartedDurable,
    hooks: &mut dyn TopologyHooks,
) -> Result<MarkerRemoved, Refused> {
    let public = p6.facts().paths().public.clone();
    let run_id = p6.facts().checked().run_id().to_owned();
    if let Err(error) = remove_marker(&public, hooks.rundir()) {
        // The run exists. Nothing is deleted, and the stale marker is repaired
        // by the next census with the lock free, or by the owner on resume.
        return Err(Refused {
            reached: Prefix::P6,
            // P7 is the step that just failed, so the marker it was removing is
            // still on disk.
            disposition: Box::new(Disposition::Committed { stale_marker: true }),
            error: Box::new(error),
            run_id,
        });
    }
    Ok(MarkerRemoved::new(p6))
}

/// P8 — `Ref.CreateIntegration`, zero-old, at the recorded base.
///
/// `resume_action`: "P7/P8: create the ref zero-old at the recorded base if
/// absent; if present == base continue (**no spend repeats**)". A ref at any
/// other SHA, a symbolic ref, and a ref checked out in some worktree all refuse
/// — and refuse *after* `run_started`, because O15 puts the ref after the event
/// and a run that exists is not un-created by a ref that cannot be published.
fn p8_create_integration_ref(
    p7: MarkerRemoved,
    hooks: &mut dyn TopologyHooks,
    refs: &dyn IntegrationRefs,
) -> Result<Started, Refused> {
    let refname = p7.record().integration_ref.0.clone();
    let base = p7.record().base_sha.0.clone();
    match ensure_integration_ref(refs, hooks.effects(), &refname, &base) {
        Ok(()) => Ok(Started::new(p7)),
        Err(error) => Err(Refused {
            reached: Prefix::P7,
            // P7 returned, so the marker is **gone**: this is the one committed
            // disposition with nothing stale left for a resume to repair.
            disposition: Box::new(Disposition::Committed {
                stale_marker: false,
            }),
            error: Box::new(error),
            run_id: p7.facts().checked().run_id().to_owned(),
        }),
    }
}

/// The integration ref at `base`, created if absent and adopted if already
/// there — the body of P8 **and** of the P7/P8 recovery step.
///
/// One function because `resume_action` gives both the same sentence, and two
/// implementations of "if present == base continue" are two places for a run
/// that was killed between P6 and P8 to be treated differently from one that
/// was not.
///
/// **Both callers exist.** P8 is one; the other is
/// [`super::recover::ensure_recorded_integration_ref`], which is the P7/P8
/// recovery step and supplies `run_started(4).integration_ref` and
/// `run_started(4).base_sha` from the authenticated record. So the sentence
/// above is a claim about a step a resume performs, and
/// [`Disposition::Committed`]'s report promises exactly that action —
/// `create::tests::the_p8_report_promises_exactly_the_resume_action_the_resume_performs`
/// keeps the two in correspondence in both directions.
///
/// # Errors
///
/// [`UpstrokeError::Refused`] when `base` is not a full hexadecimal object id
/// or is the null id (`workspace_manager::Refusal::MalformedObjectId`,
/// `NullNew`), checked here before anything is read so that a ref already at
/// the null id is not adopted as "already there"; when the ref is symbolic,
/// checked out, or at any SHA other than `base`; a Git error from the creation.
pub fn ensure_integration_ref(
    refs: &dyn IntegrationRefs,
    hooks: &mut dyn crate::workspace_manager::EffectHooks,
    refname: &str,
    base: &str,
) -> Result<(), UpstrokeError> {
    crate::workspace_manager::refuse_new(refname, base)?;
    refs.assert_publishable(refname)?;
    match refs.direct_target(refname)? {
        None => refs.create_zero_old(hooks, refname, base),
        // Already there, at the recorded base: continue. Creating it again
        // would fail zero-old, and re-pointing it would repeat a spend.
        Some(at) if at == base => Ok(()),
        Some(at) => Err(UpstrokeError::Refused {
            message: format!(
                "the integration ref `{refname}` is at {at} and this run records its base as \
                 {base}. A ref that already names another commit belongs to something else; it is \
                 never moved to make room for a run"
            ),
        }),
    }
}

/// Whether a staging file is on disk — the one label a `RunDir.Stage*` error
/// cannot decide on its own.
///
/// `stage_json` creates the `.tmp`, writes it, and *then* fsyncs it, so a
/// staging error is the second error in this sequence — `PublishCommitRecord`'s
/// is the first — whose residue is not a function of its value: nothing when the
/// create failed, a staging file when the sync did. The prefix is the coordinate
/// the operator is given and it is the census's own vocabulary (`P1Staged` is
/// reclaimable, `P3aStaged` is retained and **not** content-free), so it is
/// stat-ed rather than assumed. Read-only, and it deletes nothing: it decides a
/// name, not a disposition.
///
/// `symlink_metadata`, so a staging file that is a dangling symlink still reads
/// as residue — `startup::stale_marker_present` reads the marker the same way. A
/// stat that cannot answer reads as absent, which is what the census's own
/// `read_dir` of that directory would report for the same path.
fn staged(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

/// A path as the records spell it: canonical when the filesystem can say, and
/// the path itself when it cannot.
///
/// The fallback matters and is deliberate: the proof compares the record against
/// `canonicalize(<public>)` with the same fallback, so a filesystem that will
/// not canonicalize produces two equal non-canonical strings rather than one
/// canonical and one not.
fn canonical_string(path: &Path) -> String {
    std::fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
use self::root::SCAFFOLDING;
#[cfg(test)]
use self::seams::sealed;
#[cfg(test)]
#[allow(unused_imports)]
use super::identity::InvocationLedger;
#[cfg(test)]
#[allow(unused_imports)]
use crate::{
    agent::{AdapterSource, Caps},
    capacity::Pool,
    events::log::BarrierStep,
    gates::ShellKind,
    rundir::{
        CommitRecordPresence, PrivateHalfOwnership, RetainReason, UnboundShape,
        commit_record_after_error, prove_private_half_ownership, remove_private_husk,
        remove_public_husk, remove_unbound_husk,
    },
    runner::{InvocationId, RunFuture, RunnerCall, RunnerError, RunnerRequest},
    workspace_manager::{EffectHooks, WorkspaceManager},
};
#[cfg(test)]
#[allow(unused_imports)]
use std::sync::Mutex;
