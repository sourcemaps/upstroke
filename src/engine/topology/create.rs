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
//!   P3b–P5 — it published both records itself, one incarnation ago — with
//!   one exception: in a repository whose canonical path is not Unicode, or
//!   holds U+FFFD, the public-path conjunct fails, because the owner record
//!   holds that path as text with U+FFFD and the proof refuses every such text.
//!   There the proof answers `Retained`, so the creator keeps and reports both
//!   halves, and it still settles the execution root it claimed. A second
//!   constructor would buy nothing and would cost the field privacy six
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
use crate::events::log::{EventLog, TopologyLine, first_line_digest};
use crate::rundir::{
    CommitRecord, OwnerRecord, RepoKey, RunLock, RunPaths, publish_commit_record,
    stage_commit_record,
};
use crate::runner::Runner;
use crate::topology::effects::EventSite;
use crate::topology::events::{RunStarted4, TopologyEvent, TopologyEventBody};
use crate::topology::fold::{FrozenInputs, TopologyDelta, TopologyFold};

use super::prelock::PreLockChecked;
use super::seams::{TimeSource, TopologyHooks};

pub use steps::Started;

// ---------------------------------------------------------------------------
// The execution root (R18), and the one rule that settles it
// ---------------------------------------------------------------------------

mod root;
pub use self::root::{RootCreation, UnpublishedRoot};
#[expect(
    unused_imports,
    reason = "preserves engine::topology::create::* public re-export paths"
)]
pub use self::root::{RootSettled, settle_unpublished_root};

// ---------------------------------------------------------------------------
// The two seams P4 and P8 need
// ---------------------------------------------------------------------------

mod seams;
#[cfg_attr(
    not(test),
    expect(
        unused_imports,
        reason = "preserves engine::topology::create::* public re-export paths used by create::tests"
    )
)]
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
use steps::{CommitRecordPublished, LogOpened, RunStartedDurable};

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
    /// Where `run_started`'s timestamp comes from, and the time at which P4
    /// judges whether a bound model is retired.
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

mod provision;
mod publish;

use self::provision::{
    admit_execution_root, canonical_string, p0_create_public_dir, p1_publish_marker,
    p2_acquire_run_lock, p3a_create_private_dir, p3b_publish_owner_record,
    p3c_create_execution_root, p4_run_preflight, p5_write_plan_and_open_log,
};
pub use self::publish::ensure_integration_ref;
use self::publish::{append_error_protocol, p7_remove_marker, p8_create_integration_ref};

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
    let public_dir = match canonical_string(&public) {
        Ok(text) => text,
        Err(error) => return Err(p5.abort(Prefix::P5, error)),
    };
    let commit = CommitRecord {
        run_id: facts.checked().run_id().to_owned(),
        repo_key: facts.repo_key().as_str().to_owned(),
        public_dir,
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

#[cfg(test)]
mod tests;

#[cfg(test)]
use self::root::SCAFFOLDING;
#[cfg(test)]
use self::seams::sealed;
#[cfg(test)]
use super::identity::{InvocationLedger, PreflightIdentities};
#[cfg(test)]
use crate::{
    events::log::{BarrierStep, establish_stable_prefix},
    rundir::{
        CommitRecordPresence, CreatingMarker, PrivateHalfOwnership, RetainReason, UnboundShape,
        create_private_dir, create_public_dir, prove_private_half_ownership, publish_marker,
        publish_owner_record, remove_marker, remove_private_husk, remove_public_husk, stage_marker,
        stage_owner_record,
    },
    runner::InvocationId,
    workspace_manager::{FreshRootFailure, WorkspaceManager},
};
