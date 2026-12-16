//! The emit path and the append-error protocol.
//!
//! Everything here drives the **shared** [`HookHarness`] through
//! [`HarnessTopologyHooks`], never a private observer, because half of what
//! these tests assert is an *absence* — "no promotion, CAS, cleanup, admission,
//! report" — and an absence measured on an observer only one family reports to
//! is an absence of evidence rather than evidence of absence. Every such
//! assertion here is paired with a **control** that drives the very site it
//! claims did not run, through the same harness, so a vacuous scan fails.
//!
//! Three constraints shaped the file and are worth stating once:
//!
//! * `src/engine/topology/**` is a `TOPOLOGY_MODULE`. Raw `std::fs` mutation
//!   and `std::process::Command` are on the effect denylist **in tests too**,
//!   so every byte on disk here arrives through a funnel: the run directories
//!   through [`RunPaths::create`], the log through `Event.OpenLog`, the lines
//!   through `Event.Append*`, the commit record through
//!   `RunDir.{Stage,Publish}CommitRecord`. Which means the fault shapes are the
//!   **error-return** halves of `T-APPEND` — (e-w), (e-u), (e-s) — and the kill
//!   halves (w), (u), (s) are `src/events/log/tests.rs`'s, beside the kill
//!   apparatus that already exists there.
//! * A function may not be its own oracle. "Whether the proven prefix contains
//!   the line" is checked here against bytes read back off disk with
//!   [`std::fs::read`], never against [`AppendOutcome`].
//! * Cumulative ledgers hide orderings (`PR5-WORKSPACE-022`). Every ordering
//!   assertion below clears its ledger first and reads the sequence that
//!   follows.

use std::ops::Deref;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::*;
use crate::engine::topology::identity::{AttemptIdentities, ReservationKind};
use crate::engine::topology::scaffold::KILL_CHILD_BOUND;
use crate::engine::topology::seams::HarnessTopologyHooks;
use crate::events::log::{
    HarnessEventHooks, INJECTED_PREFIX, StablePrefix, SyncTarget, WrittenShape,
    establish_stable_prefix,
};
use crate::events::{BindingSummary, BudgetKind, ChainSummary, GateSummary, PoolExhausted};
use crate::gates::ShellKind;
use crate::ir::{
    Artifact, ArtifactId, Effort, Plan, PlanSource, ResolvedEffortPolicy, Task, TaskId, TaskKind,
    Tier,
};
use crate::review::ReviewPlan;
use crate::rundir::scratch_tree::{
    ScratchReclaimFailure, ScratchTree, ScratchTreeOwnership, acquire, proves_absent,
    refuse_to_reclaim, remove_scratch_tree, report_reclaim_failure,
};
use crate::rundir::{
    CommitRecord, CommitRecordPresence, NoHooks, RunDirClass, RunDirHooks, RunPaths,
    classify_run_dir, commit_record_after_error, publish_commit_record, stage_commit_record,
};
use crate::topology::effects::{
    EffectSiteId, EventSite, HookHarness, HookPhase, Injection, InjectionMode, RunDirSite,
    SubEffectPoint,
};
use crate::topology::events::{
    AttemptNumber, BudgetExceeded4, CommitSha, Epoch, GenerationId, GitRef, IncarnationId,
    RunStarted4, RunnerContract, RunnerKind, RunnerPolicy, TopologyLimits,
};
use crate::topology::paths::{PathGrammar, PathPolicy, PathPolicyVersion};
use crate::topology::registry::{TaskKey, TaskRegistry};
use crate::topology::schema::TOPOLOGY_SCHEMA;
use crate::util::{DurableRecord, DurableStep};

#[cfg(test)]
mod durability;
#[cfg(test)]
mod kills;
#[cfg(test)]
mod protocol;
#[cfg(test)]
mod scratch_guard;

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

const RUN_ID: &str = "01KZTPR7D00000000000000001";
const INCARNATION: &str = "01KZTPR7D0000000000000000A";
const NORMALIZED_DIGEST: &str =
    "sha256:9999999999999999999999999999999999999999999999999999999999999999";
const AAY: TaskKey = TaskKey(0);

/// The gate timeout the fixture builds, and the one a replay of it yields.
/// Written out rather than computed from the codec, which would make the codec
/// its own oracle.
const LOSSY_CONSTRUCTED: Duration = Duration::from_micros(60_000_123);
const LOSSY_AS_READ_BACK: Duration = Duration::from_millis(60_000);

/// The gate timeout a run record — live or replayed — actually holds.
#[track_caller]
fn gate_timeout(started: &RunStarted4) -> Duration {
    started
        .gate_cmds
        .first()
        .expect("the fixture records one gate")
        .timeout
}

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
/// A function pointer rather than a hook site: two witnesses need a reclaim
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
/// the two cleanup-failure witnesses exercise is this file's handling of a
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
    /// [`spend`] everywhere except the two cleanup-failure witnesses.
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
struct Scratch {
    /// The one owner. `Arc::strong_count` is the holder count, and the tree
    /// outlives every handle.
    inner: Arc<OwnedTree>,
}

/// So every `paths.public`, `paths.events()` and `resume(&paths)` in this file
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
    fn acquire(tag: &str) -> Self {
        let (scratch, created) = Self::acquire_hooked(tag, &mut NoHooks);
        created.expect("the run directories");
        scratch
    }

    /// [`acquire`](Self::acquire) with the creation observed, and its outcome
    /// handed back rather than unwrapped.
    fn acquire_hooked(tag: &str, hooks: &mut dyn RunDirHooks) -> (Self, Result<(), UpstrokeError>) {
        Self::acquire_under(&std::env::temp_dir(), tag, spend, hooks)
    }

    /// A tree whose reclaim refuses — the two cleanup-failure witnesses, and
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
fn confirmed_absent(path: &Path) -> bool {
    proves_absent(path)
}

/// Presence, answered by the same stat rather than by a predicate that folds
/// every error into `false`.
///
/// The `is_dir` and `is_file` assertions elsewhere in this file keep their own
/// predicates deliberately: each claims a *shape*, and an error direction there
/// fails the assertion it is written under, which is the safe way round. Only
/// the absence direction had to move.
#[must_use]
fn confirmed_present(path: &Path) -> bool {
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

/// A clock that does not move, so a committed line is a literal.
#[derive(Debug, Clone, Copy)]
struct FixedClock(&'static str);

impl TimeSource for FixedClock {
    fn now_rfc3339(&self) -> String {
        self.0.to_owned()
    }
}

/// One task, one artifact. Small on purpose: the registry derivation is not
/// what is under test here, and a fixture that fails to authenticate fails
/// every test in the file with the same message.
fn plan() -> Plan {
    Plan {
        source: PlanSource {
            adapter: "markdown".to_owned(),
            hash: "emit-frozen-hash".to_owned(),
        },
        tasks: vec![Task {
            id: TaskId::from("aay"),
            kind: TaskKind::Test,
            title: "the only task".to_owned(),
            body: "a body long enough to be a body".to_owned(),
            depends_on: Vec::new(),
            acceptance: vec!["it passes".to_owned()],
            path_hints: vec!["src/aay/".to_owned()],
            suggested_tier: Some(Tier::Small),
            min_tier: None,
            artifacts_in: Vec::new(),
            artifacts_out: vec![ArtifactId::from("aay-out")],
        }],
        artifacts: vec![Artifact {
            id: ArtifactId::from("aay-out"),
            produced_by: Some(TaskId::from("aay")),
        }],
    }
}

fn inputs() -> FrozenInputs {
    FrozenInputs {
        plan: plan(),
        normalized_plan_digest: NORMALIZED_DIGEST.to_owned(),
    }
}

/// The run record with the digest field nothing has filled in yet, so the
/// digest can be derived from it without being derived from itself.
fn run_started_unauthenticated() -> RunStarted4 {
    let plan = plan();
    RunStarted4 {
        schema: TOPOLOGY_SCHEMA,
        upstroke_version: "0.2.0".to_owned(),
        run_id: RUN_ID.to_owned(),
        incarnation: IncarnationId(INCARNATION.to_owned()),
        runner: RunnerPolicy {
            kind: RunnerKind::Host,
            policy: RunnerContract::HostV1,
            image: None,
            credential_volumes: None,
            mounts: Vec::new(),
        },
        probed_agents: vec!["claude-code".to_owned(), "copilot".to_owned()],
        shell: ShellKind::Sh,
        branch: format!("upstroke/run-{RUN_ID}"),
        integration_ref: GitRef::from("refs/upstroke/integration"),
        base_sha: CommitSha::from("0f5c1c4"),
        execution_root: "/var/lib/upstroke/roots".to_owned(),
        private_dir: "/var/lib/upstroke/private".to_owned(),
        plan_path: "docs/plan.md".to_owned(),
        config_path: Some("upstroke.toml".to_owned()),
        plan_hash: plan.source.hash.clone(),
        normalized_plan_digest: NORMALIZED_DIGEST.to_owned(),
        registry_digest: String::new(),
        path_policy: PathPolicy {
            version: PathPolicyVersion::V2,
            case_fold: false,
            grammar: PathGrammar::Globset,
        },
        limits: TopologyLimits {
            max_parallel: 3,
            max_defers: 2,
            max_merge_repairs: 1,
        },
        gates: vec!["fmt".to_owned()],
        gates_from_config: true,
        gate_cmds: vec![GateSummary {
            name: "fmt".to_owned(),
            cmd: "cargo fmt --check".to_owned(),
            // **Deliberately sub-millisecond.** `GateSummary.timeout` is the
            // one field reachable from a `run_started` whose wire codec is
            // lossy (`duration_ms`), and without a lossy value in the fixture
            // "`emit` uses the round-tripped event" is not a testable claim at
            // all: `Ok(written) -> Ok(event)` is invisible to any comparison
            // whose inputs round-trip unchanged, which is how
            // `PR5-CORRECTNESS-015` survived a whole suite. It is not a digest
            // input (`TaskRegistry::originals_with_agents` never reads
            // `gate_cmds`), so the record still authenticates.
            timeout: LOSSY_CONSTRUCTED,
            shell: ShellKind::Sh,
        }],
        interaction_mode: "never".to_owned(),
        chains: vec![ChainSummary {
            task: "aay".to_owned(),
            tiers: vec![Tier::Small, Tier::Mid],
            attempts_per: 2,
            bindings: Some(vec![
                BindingSummary {
                    tier: Tier::Small,
                    agent: "claude-code".to_owned(),
                    model: "claude-small".to_owned(),
                    pinned: false,
                },
                BindingSummary {
                    tier: Tier::Mid,
                    agent: "copilot".to_owned(),
                    model: "copilot-mid".to_owned(),
                    pinned: true,
                },
            ]),
        }],
        effort_policy: ResolvedEffortPolicy {
            small: Effort::Low,
            mid: Effort::Medium,
            frontier: Effort::High,
            review: Effort::XHigh,
        },
        reviews: ReviewPlan {
            enabled: Some(false),
            alternative_available: Some(false),
            pass_timeout_secs: Some(1_337),
            primary: None,
            alternative: None,
            second_opinion: vec![None],
        },
    }
}

fn run_started() -> RunStarted4 {
    let unauthenticated = run_started_unauthenticated();
    let digest = TaskRegistry::originals_with_agents(
        &plan(),
        &unauthenticated.registry_record(),
        &unauthenticated.probed_agents,
    )
    .expect("the fixture record derives a registry")
    .digest();
    RunStarted4 {
        registry_digest: digest,
        ..unauthenticated
    }
}

/// `Event.AppendFirst`: the run's commitment boundary.
fn run_started_body() -> TopologyEventBody {
    TopologyEventBody::RunStarted {
        data: Box::new(run_started()),
    }
}

/// `Event.Append`, and the one whose application the fold *shows*:
/// [`TopologyFold::budget_stop`] is `None` before it and `Some` after, so
/// "the delta was applied" and "the delta was not applied" are two different
/// observable states rather than two descriptions of one.
fn budget_body() -> TopologyEventBody {
    TopologyEventBody::BudgetExceeded {
        data: BudgetExceeded4 {
            epoch: Epoch(0),
            budget: BudgetKind::Run,
            limit_usd: 12.5,
            spent_usd: 13.0,
            key: Some(AAY),
        },
    }
}

/// `Event.AppendInformational`: one of the three kinds the frozen lenient class
/// names.
fn pool_body() -> TopologyEventBody {
    TopologyEventBody::PoolExhausted {
        data: PoolExhausted {
            pool: "claude-code".to_owned(),
            agent: "claude-code".to_owned(),
            reset_at: Some("2026-08-23T10:00:00Z".to_owned()),
            detail: "usage limit reached".to_owned(),
        },
    }
}

/// The whole of what one emit borrows, plus the harness the five families
/// record into.
struct Fixture {
    harness: Arc<Mutex<HookHarness>>,
    hooks: HarnessTopologyHooks,
    identity: RunIdentity,
    fold: TopologyFold,
    log: EventLog,
    reservations: Reservations,
    invocations: InvocationLedger,
    warnings: Vec<String>,
    events: Vec<TopologyEvent>,
    clock: FixedClock,
    /// **Last, and that is a guarantee rather than a layout accident.** A
    /// struct's fields drop in *declaration* order, so this drops after `log` —
    /// and `log` holds an open handle on `events.jsonl` inside this very tree.
    /// Windows refuses to remove a directory while a handle beneath it is open,
    /// so a `paths` declared first would turn every fixture drop on that host
    /// into a failed reclaim, which [`OwnedTree`]'s `Drop` raises.
    ///
    /// The rule inverts for locals: a block drops its bindings in *reverse*
    /// declaration order, so a [`Scratch`] bound before its `EventLog` is
    /// likewise reclaimed after it.
    paths: Scratch,
}

impl Fixture {
    /// A fresh run: directories created, and the append handle taken through
    /// the barrier exactly as P5 takes it ("a fresh run's `Event.OpenLog` at P5
    /// creates an empty log, so the barrier is trivially established").
    fn new(tag: &str) -> Self {
        let paths = Scratch::acquire(tag);
        let harness = Arc::new(Mutex::new(HookHarness::new()));
        let mut hooks = HarnessTopologyHooks::new(Arc::clone(&harness)).recording_durability();
        let mut warnings = Vec::new();
        let prefix = establish_stable_prefix(
            &paths.events(),
            inputs(),
            None,
            &mut warnings,
            hooks.events(),
        )
        .expect("an empty log establishes the barrier trivially");
        let (log, bytes, _events, fold) = prefix.into_log_and_fold();
        assert!(bytes.is_empty(), "a fresh run has no prefix");
        Self {
            paths,
            harness,
            hooks,
            identity: RunIdentity {
                run_id: RUN_ID.to_owned(),
                inputs: inputs(),
                committed_first_line_sha256: None,
            },
            fold,
            log,
            reservations: Reservations::new(),
            events: Vec::new(),

            invocations: InvocationLedger::new(),
            warnings,
            clock: FixedClock("2026-08-23T09:41:02Z"),
        }
    }

    /// A run whose `run_started` is durable — the state every later append
    /// happens in.
    fn started(tag: &str) -> Self {
        let mut fixture = Self::new(tag);
        fixture
            .emit(run_started_body())
            .expect("the fixture's run_started applies and appends");
        assert!(fixture.fold.started().is_some());
        fixture
    }

    fn emit(&mut self, body: TopologyEventBody) -> Result<TopologyEvent, EmitError> {
        let mut state = EmitState {
            fold: &mut self.fold,
            log: &mut self.log,
            events: &mut self.events,
            reservations: &mut self.reservations,
            warnings: &mut self.warnings,
        };
        emit(
            &self.identity,
            &mut state,
            &self.clock,
            body,
            &mut self.hooks,
        )
    }

    fn arm(&self, site: EventSite, point: SubEffectPoint, mode: InjectionMode) {
        self.harness
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .arm(EffectSiteId::Event(site), point, mode)
            .expect("the frozen inventory declares this coordinate");
    }

    fn disarm(&self) {
        self.harness
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .disarm();
    }

    fn log_path(&self) -> std::path::PathBuf {
        self.paths.events()
    }

    fn log_bytes(&self) -> Vec<u8> {
        read(&self.paths.events())
    }

    /// The Event funnel's own durability trace, for the log and nothing else.
    fn durability(&self) -> Vec<DurableRecord> {
        self.hooks
            .event_observer()
            .ledger()
            .records_for(&self.paths.events())
    }

    /// Forget the trace so far, so the next sequence reads on its own.
    fn clear_durability(&self) {
        self.hooks.event_observer().ledger().clear();
    }

    /// Every `(site, phase)` the five families reported, in first-observation
    /// order, together with what they merely reached.
    fn sites_touched(&self) -> Vec<EffectSiteId> {
        let harness = self
            .harness
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        harness
            .coverage()
            .iter()
            .chain(harness.reached())
            .map(|seen| seen.site)
            .collect()
    }

    /// Every site outside the Event group that any funnel ran.
    ///
    /// The append-error protocol's whole negative half is about these: "no
    /// promotion, CAS, cleanup, admission, report, question payload, or other
    /// fold-derived mutation". Derived from the harness rather than from a list
    /// of sites somebody thought of, so a group added later is caught.
    fn non_event_sites(&self) -> Vec<EffectSiteId> {
        let mut sites: Vec<EffectSiteId> = self
            .sites_touched()
            .into_iter()
            .filter(|site| !matches!(site, EffectSiteId::Event(_)))
            .collect();
        sites.dedup();
        sites
    }

    /// The control every absence assertion is paired with: drive one real
    /// fold-derived effect through the same bundle and prove the scan sees it.
    ///
    /// `RunDir.WriteReport` on purpose — the report from memory is the exact
    /// thing `Run::drain_and_report` does and the protocol forbids.
    fn drive_a_report(&mut self) {
        crate::rundir::write_report(
            &self.paths.public,
            &self.paths.private,
            &"a report",
            self.hooks.rundir(),
        )
        .expect("the control report is written");
    }
}

fn read(path: &Path) -> Vec<u8> {
    std::fs::read(path).expect("the log is readable")
}

/// A fold built the way a fresh process builds one: recovery step (a1), over
/// whatever prefix survived.
fn resume(paths: &RunPaths) -> StablePrefix {
    let mut warnings = Vec::new();
    establish_stable_prefix(
        &paths.events(),
        inputs(),
        None,
        &mut warnings,
        &mut crate::events::log::NoEventHooks,
    )
    .expect("the surviving prefix replays")
}

/// Replay twice equal, after a recovery: the log's bytes on disk replayed twice,
/// the two states equal to each other and to the state of the fold the next
/// process recovers from the same prefix ([`resume`]).
#[track_caller]
fn assert_replays_twice_to_the_next_open(paths: &RunPaths) {
    let events = TopologyFold::parse_log(&read(&paths.events())).expect("the log parses");
    let once = TopologyFold::replay(inputs(), &events).expect("the log replays");
    let twice = TopologyFold::replay(inputs(), &events).expect("the log replays again");
    assert_eq!(once.state(), twice.state(), "two replays disagree");
    assert_eq!(
        resume(paths).fold().state(),
        once.state(),
        "the next open's fold and a replay of the log disagree"
    );
}

#[track_caller]
fn append_error(error: &EmitError) -> &UncancelledAppend {
    error
        .append_error()
        .unwrap_or_else(|| panic!("not an outcome-unknown append: {error}"))
}

// ---------------------------------------------------------------------------
// The first append: the run's commitment boundary
// ---------------------------------------------------------------------------

/// `T-APPEND`: "a torn or absent first line is a non-committed run (T-RUNSTART
/// P5, **or P5b if the commit record exists** — the creator deletes nothing
/// after P5b)"; and, for `Event.AppendFirst`, "the creator additionally never
/// deletes either half (the commit record already exists) and reports the run
/// as committed, as a retained possibly committed husk, or as undetermined and
/// retained".
///
/// Both halves of "per commit record", in one test, because the classification
/// is identical on both sides and only the record decides what may be done
/// about it. A test that drove one side would pass with the record never read.
#[test]
fn torn_first_line_is_husk_or_possibly_committed_per_commit_record() {
    // (a) No commit record. A run killed before P5b: the first line is torn,
    //     so the directory is a husk and the creator may remove both halves.
    let mut before_p5b = Fixture::new("torn-first-no-record");
    before_p5b.arm(
        EventSite::AppendFirst,
        SubEffectPoint::Written,
        InjectionMode::ErrorReturn,
    );
    let error = before_p5b
        .emit(run_started_body())
        .expect_err("the partial write fails the append");
    let torn = append_error(&error);
    assert_eq!(torn.site, EventSite::AppendFirst);

    assert_eq!(
        classify_run_dir(&before_p5b.paths.public),
        RunDirClass::Husk,
        "a torn first line is not a committed first line"
    );
    assert_eq!(
        commit_record_after_error(&before_p5b.paths.private),
        CommitRecordPresence::Absent
    );
    assert!(
        commit_record_after_error(&before_p5b.paths.private).permits_deletion(),
        "before P5b the creator, which holds both locks, may remove both halves"
    );

    // (b) The commit record exists — which at `Event.AppendFirst` it always
    //     does, because P5b precedes P6. Same torn first line; a different
    //     answer about what may be done with it.
    let mut after_p5b = Fixture::new("torn-first-with-record");
    let record = CommitRecord {
        run_id: RUN_ID.to_owned(),
        repo_key: "0123456789abcdef".to_owned(),
        public_dir: after_p5b.paths.public.display().to_string(),
        incarnation: INCARNATION.to_owned(),
        run_started_sha256: "sha256:".to_owned() + &"a".repeat(64),
    };
    stage_commit_record(&after_p5b.paths.private, &record, after_p5b.hooks.rundir())
        .expect("P5b stages");
    publish_commit_record(&after_p5b.paths.private, after_p5b.hooks.rundir())
        .expect("P5b publishes");

    after_p5b.arm(
        EventSite::AppendFirst,
        SubEffectPoint::Written,
        InjectionMode::ErrorReturn,
    );
    let error = after_p5b
        .emit(run_started_body())
        .expect_err("the partial write fails the append");
    let torn = append_error(&error);

    assert_eq!(
        classify_run_dir(&after_p5b.paths.public),
        RunDirClass::Husk,
        "the classification does not read the commit record"
    );
    assert_eq!(
        commit_record_after_error(&after_p5b.paths.private),
        CommitRecordPresence::Present
    );
    assert!(
        !commit_record_after_error(&after_p5b.paths.private).permits_deletion(),
        "after P5b nothing deletes either half"
    );

    // The protocol's own report for that shape.
    assert_eq!(
        torn.outcome,
        AppendOutcome::Absent,
        "the torn tail was truncated"
    );
    assert_eq!(
        torn.creator_disposition(),
        Some(FirstAppendDisposition::RetainedPossiblyCommitted)
    );
    assert!(
        torn.to_string().contains("neither half is deleted"),
        "{torn}"
    );

    // And it kept its word: both halves survived the protocol.
    assert!(
        after_p5b.paths.public.is_dir(),
        "the public half was removed"
    );
    // `"committed.json"` is spelt here on purpose; do not replace it with
    // `rundir::COMMIT_RECORD` (`SWEEP-NAMES-003`). Measured on 2026-09-04:
    // rename that constant and its staged sibling, update the deliberate
    // literal-pinning test as a renamer would, and this is the **only** test of
    // 1,924 that fails. Until `DESIGN.md` §15 says what compatibility these
    // wire names carry (`SWEEP-NAMES-008`), that makes this literal the one
    // thing standing between a rename and a proof that stats the NEW spelling
    // in an old P5b directory — where the OLD `committed.json` is present and
    // the new name is absent — and reads that absence as licence to delete
    // committed private data.
    assert!(
        after_p5b.paths.private.join("committed.json").is_file(),
        "the private half was removed"
    );

    // The disposition is scoped to the first append and to nothing else. The
    // control that says so: the same protocol at `Event.Append` has none.
    let mut later = Fixture::started("torn-first-control");
    later.arm(
        EventSite::Append,
        SubEffectPoint::Written,
        InjectionMode::ErrorReturn,
    );
    let error = later
        .emit(budget_body())
        .expect_err("the partial write fails");
    assert_eq!(append_error(&error).site, EventSite::Append);
    assert_eq!(
        append_error(&error).creator_disposition(),
        None,
        "a later append's outcome says nothing about the run's commitment"
    );
}

// ---------------------------------------------------------------------------
// The append-error protocol, one fault shape at a time
// ---------------------------------------------------------------------------

/// `append_error_protocol`: "when the barrier's sync fails, the reread is
/// unstable, or the replay refuses, it ends the command **without asserting
/// either** (outcome undetermined …) and still performs no retry, report from
/// memory, cleanup, or fold mutation".
#[test]
fn append_error_with_failed_prefix_sync_reports_undetermined_without_effects() {
    let mut fixture = Fixture::started("undetermined");
    let before = fixture.log_bytes();

    // Both faults at once: the append fails, and so does the barrier the
    // protocol then tries to establish.
    fixture.arm(
        EventSite::Append,
        SubEffectPoint::WrittenFull,
        InjectionMode::ErrorReturn,
    );
    fixture.arm(
        EventSite::OpenLog,
        SubEffectPoint::SyncPrefix,
        InjectionMode::ErrorReturn,
    );
    let error = fixture
        .emit(budget_body())
        .expect_err("the flush was made to fail");
    let failed = append_error(&error);

    match &failed.outcome {
        AppendOutcome::Undetermined { step, detail } => {
            assert_eq!(*step, BarrierStep::SyncPrefix);
            assert!(!detail.is_empty(), "the refusal says what it found");
        }
        other => panic!("a barrier that did not hold asserted an outcome: {other:?}"),
    }
    // Asserting *neither* is the point, so both words are checked absent.
    let rendered = failed.to_string();
    assert!(rendered.contains("undetermined"), "{rendered}");
    assert!(
        !rendered.contains("committed and durable"),
        "it asserted presence: {rendered}"
    );
    assert!(
        !rendered.contains("the previous prefix stands"),
        "it asserted absence: {rendered}"
    );

    // No retry: exactly one line was appended and nothing touched it after.
    let after = read(&fixture.log_path());
    assert!(after.starts_with(&before));
    assert_eq!(
        after.len() - before.len(),
        after[before.len()..].len(),
        "arithmetic sanity for the slice below"
    );
    assert!(after[before.len()..].ends_with(b"\n"));
    assert_eq!(
        after
            .windows(after.len() - before.len())
            .filter(|w| *w == &after[before.len()..])
            .count(),
        1,
        "the append was retried"
    );

    // No effects, and the fold is poisoned rather than mutated.
    assert!(fixture.fold.is_poisoned());
    assert_eq!(fixture.fold.budget_stop(), None);
    assert!(
        fixture.non_event_sites().is_empty(),
        "a fold-derived effect ran: {:?}",
        fixture.non_event_sites()
    );
    assert!(confirmed_absent(&fixture.paths.public.join("report.json")));
    assert!(failed.resumable());

    // The control: the scan can see a fold-derived effect when there is one.
    fixture.drive_a_report();
    assert!(
        fixture
            .non_event_sites()
            .contains(&EffectSiteId::RunDir(RunDirSite::WriteReport)),
        "the absence above was not measurable"
    );
}

// ---------------------------------------------------------------------------
// The emit path's own order
// ---------------------------------------------------------------------------

/// A refusal from *before* the append was entered is not an outcome-unknown
/// append, and the protocol does not run for it.
///
/// The distinction is decidable rather than described: the funnel poisons its
/// handle on every entered failure and on no pre-entry one, so `emit` reads
/// `poisoned_at` on both sides of the call. Without that, a poisoned-handle
/// refusal would run the whole protocol — poison the fold, cancel the
/// reservations, reopen the log — for an append that never touched a byte.
#[test]
fn a_refusal_before_the_append_was_entered_does_not_run_the_protocol() {
    let mut fixture = Fixture::started("not-entered");
    let sealed = fixture.log_bytes();

    // Poison the handle without poisoning the fold, which is exactly the state
    // the funnel is in after an entered failure and the fold is not.
    fixture.arm(
        EventSite::Append,
        SubEffectPoint::Synced,
        InjectionMode::ErrorReturn,
    );
    let error = fixture.emit(budget_body()).expect_err("the sync fails");
    assert!(error.append_error().is_some());
    assert!(fixture.log.poisoned_at().is_some());
    fixture.disarm();

    // Now un-poison the fold, leaving the handle poisoned. A real coordinator
    // never reaches this state; the point is that if it did, the protocol would
    // not run a second time on an append that was refused at the door.
    fixture.fold = resume(&fixture.paths).into_log_and_fold().3;
    let after_reopen = fixture.log_bytes();
    let error = fixture
        .emit(pool_body())
        .expect_err("a poisoned handle appends nothing");
    match &error {
        EmitError::NotEntered(cause) => {
            assert!(cause.to_string().contains("handle is poisoned"), "{cause}")
        }
        other => panic!("a pre-entry refusal ran the protocol: {other}"),
    }
    assert!(error.wrote_nothing());
    assert_eq!(
        fixture.log_bytes(),
        after_reopen,
        "a refusal at the door still wrote"
    );
    assert!(
        after_reopen.starts_with(&sealed) && after_reopen.len() > sealed.len(),
        "the first failure's line is durable, so the second emit really is a later one"
    );
    assert!(
        !fixture.fold.is_poisoned(),
        "the protocol ran for an append that was never entered"
    );
    // And nothing else the protocol does happened either.
    assert!(fixture.reservations.is_empty() && fixture.invocations.balances());
    assert!(
        fixture.non_event_sites().is_empty(),
        "{:?}",
        fixture.non_event_sites()
    );
}

// ---------------------------------------------------------------------------
// The scratch guard itself
//
// Everything above owns a run-directory tree for the length of one test. The
// two tests below measure reclaim on both exits and an unwinding failure with
// no observer on the slot; `scratch_guard` measures the rest of that ownership
// (that a root is taken rather than found, that a creation which fails part-way
// still leaves a guard over what it did create, that a failed reclaim is
// reported on the normal path and suppressed on the unwinding one, and that an
// absence claim is proof rather than a stat that declined to answer).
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

// ---------------------------------------------------------------------------
// The informational append's phases and points, each driven to its recovery
// ---------------------------------------------------------------------------

const INFORMATIONAL_KILL_CHILD: &str =
    "engine::topology::emit::tests::informational_append_kill_child";
const INFORMATIONAL_LOG_ENV: &str = "UPSTROKE_TEST_INFORMATIONAL_LOG";
const INFORMATIONAL_COORDINATE_ENV: &str = "UPSTROKE_TEST_INFORMATIONAL_COORDINATE";
const INFORMATIONAL_TS: &str = "2026-08-23T09:41:05Z";

/// The event observer with a kill at one phase of `Event.AppendInformational`.
///
/// `EventHooks::phase` answers nothing, so no injection can be armed at a
/// phase: the observer records it and then ends the process itself, exporting
/// the observation first because an aborted process never reaches the drop
/// that would write it.
struct InformationalPhaseKill {
    inner: HarnessEventHooks,
    at: Option<HookPhase>,
}

impl crate::events::log::EventHooks for InformationalPhaseKill {
    fn phase(&mut self, site: EventSite, phase: HookPhase) {
        self.inner.phase(site, phase);
        if site == EventSite::AppendInformational && self.at == Some(phase) {
            let _ = crate::observations::Exported::new(Arc::clone(self.inner.harness()))
                .carried(Injection::Kill);
            std::process::abort();
        }
    }

    fn point(&mut self, site: EventSite, point: SubEffectPoint, mode: InjectionMode) -> Injection {
        self.inner.point(site, point, mode)
    }

    fn written_kill_shape(&mut self, site: EventSite) -> WrittenShape {
        self.inner.written_kill_shape(site)
    }

    fn durability_ledger(&self) -> crate::util::DurabilityLedger {
        self.inner.durability_ledger()
    }

    fn synced(&mut self, record: &crate::events::log::SyncRecord) {
        self.inner.synced(record);
    }
}

/// Every family of the production bundle, with the event family swapped for
/// [`InformationalPhaseKill`].
struct InformationalKillHooks {
    inner: HarnessTopologyHooks,
    events: InformationalPhaseKill,
}

impl TopologyHooks for InformationalKillHooks {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        self.inner.effects()
    }

    fn rundir(&mut self) -> &mut dyn RunDirHooks {
        self.inner.rundir()
    }

    fn events(&mut self) -> &mut dyn crate::events::log::EventHooks {
        &mut self.events
    }

    fn container(&mut self) -> &mut dyn crate::runner::container::ContainerHooks {
        self.inner.container()
    }

    fn spawn(&mut self) -> &mut dyn crate::agent::proc::SpawnHooks {
        self.inner.spawn()
    }
}

/// The `pool_exhausted` line an append stamped at `ts` writes, byte for byte.
fn informational_line(ts: &str) -> Vec<u8> {
    TopologyLine::round_trip(&TopologyEvent {
        ts: ts.to_owned(),
        body: pool_body(),
    })
    .expect("a pool_exhausted survives its own wire format")
    .0
    .committed_bytes()
    .to_vec()
}

/// Reopens the parent's started run through the barrier, as a fresh process
/// does, and emits one `pool_exhausted` with a kill armed at the coordinate
/// `UPSTROKE_TEST_INFORMATIONAL_COORDINATE` names. Reaching the panic means the
/// kill did not land.
#[test]
#[ignore = "spawned as a subprocess by the informational append kill witnesses"]
fn informational_append_kill_child() {
    let path = PathBuf::from(
        std::env::var(INFORMATIONAL_LOG_ENV).expect("the parent names the run's log"),
    );
    let coordinate =
        std::env::var(INFORMATIONAL_COORDINATE_ENV).expect("the parent names the coordinate");
    let harness = Arc::new(Mutex::new(HookHarness::new()));
    let shape = if coordinate == "written-torn" {
        WrittenShape::Torn
    } else {
        WrittenShape::Complete
    };
    let (point, at) = match coordinate.as_str() {
        "before" => (None, Some(HookPhase::Before)),
        "after" => (None, Some(HookPhase::After)),
        "written-torn" | "written-complete" => (Some(SubEffectPoint::Written), None),
        "synced" => (Some(SubEffectPoint::Synced), None),
        other => panic!("`{other}` is not a coordinate of the informational append"),
    };
    if let Some(point) = point {
        harness
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .arm(
                EffectSiteId::Event(EventSite::AppendInformational),
                point,
                InjectionMode::Kill,
            )
            .expect("the point supports a kill");
    }
    let mut hooks = InformationalKillHooks {
        inner: HarnessTopologyHooks::new(Arc::clone(&harness)),
        events: InformationalPhaseKill {
            inner: HarnessEventHooks::new(Arc::clone(&harness)).with_written_kill_shape(shape),
            at,
        },
    };
    let mut warnings = Vec::new();
    let (mut log, _bytes, mut events, mut fold) =
        establish_stable_prefix(&path, inputs(), None, &mut warnings, hooks.events())
            .expect("the parent's started run reopens through the barrier")
            .into_log_and_fold();
    let mut reservations = Reservations::new();
    let emitted = emit(
        &RunIdentity {
            run_id: RUN_ID.to_owned(),
            inputs: inputs(),
            committed_first_line_sha256: None,
        },
        &mut EmitState {
            fold: &mut fold,
            log: &mut log,
            events: &mut events,
            reservations: &mut reservations,
            warnings: &mut warnings,
        },
        &FixedClock(INFORMATIONAL_TS),
        pool_body(),
        &mut hooks,
    );
    panic!("the kill at `{coordinate}` did not take this process: {emitted:?}");
}

/// A started run, and the child killed at `coordinate` while it appends.
///
/// The child must die by the armed abort within `KILL_CHILD_BOUND`. Its exit status
/// is read through `workspace_manager::fixture::died_by_abort`, so a child still
/// running at the bound (killed and reaped there), a child that exits on its own
/// and a child something else ended all fail here, naming the coordinate. The
/// process funnel's `ProcessOutput` could not tell those apart from the abort: on
/// Unix it carries no signal, and the funnel's own terminations at its timeout and
/// its output limit left no code either.
fn kill_the_informational_append(tag: &str, coordinate: &str) -> (Fixture, Vec<u8>) {
    use crate::workspace_manager::fixture::{died_by_abort, run_kill_child_within};

    let fixture = Fixture::started(tag);
    let before = fixture.log_bytes();
    let log = fixture.log_path();
    let status = run_kill_child_within(
        INFORMATIONAL_KILL_CHILD,
        &[
            (INFORMATIONAL_LOG_ENV, log.as_os_str()),
            (
                INFORMATIONAL_COORDINATE_ENV,
                std::ffi::OsStr::new(coordinate),
            ),
        ],
        KILL_CHILD_BOUND,
    );
    assert!(
        status.as_ref().is_some_and(died_by_abort),
        "`{coordinate}`: the kill child did not die by the armed abort within {KILL_CHILD_BOUND:?}: \
         {status:?} (`None` is a child still running at the bound, killed and reaped there)"
    );
    (fixture, before)
}

/// The next open over what the kill left, and the log replayed twice.
#[track_caller]
fn the_next_open_converges(fixture: &Fixture, expected: &[u8], coordinate: &str) -> StablePrefix {
    let prefix = resume(&fixture.paths);
    assert_eq!(
        String::from_utf8_lossy(prefix.bytes()),
        String::from_utf8_lossy(expected),
        "`{coordinate}`: the prefix the next open proves"
    );
    assert_eq!(
        String::from_utf8_lossy(&read(&fixture.log_path())),
        String::from_utf8_lossy(expected),
        "`{coordinate}`"
    );
    let once = TopologyFold::replay(inputs(), prefix.events()).expect("the prefix replays");
    let twice = TopologyFold::replay(inputs(), prefix.events()).expect("the prefix replays again");
    assert_eq!(
        once.state(),
        twice.state(),
        "`{coordinate}`: replay twice equal"
    );
    assert_eq!(prefix.fold().state(), once.state(), "`{coordinate}`");
    prefix
}

/// Gate 5's strict re-audit, row 115: `Event.AppendInformational` before.
///
/// Nothing of the line is written, and the tabled action is the site's own
/// before-phase action from that prefix: the next process's barrier proves
/// the run as it was, and the append performed through the handle it hands out
/// lands exactly the line the dead process never wrote.
#[test]
fn a_kill_before_the_informational_append_leaves_the_prefix_and_the_next_process_appends_the_line()
{
    let (fixture, before) = kill_the_informational_append("informational-before", "before");
    let (mut log, _bytes, mut events, mut fold) =
        the_next_open_converges(&fixture, &before, "before").into_log_and_fold();
    let harness = Arc::new(Mutex::new(HookHarness::new()));
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&harness));
    let mut reservations = Reservations::new();
    let mut warnings = Vec::new();
    emit(
        &RunIdentity {
            run_id: RUN_ID.to_owned(),
            inputs: inputs(),
            committed_first_line_sha256: None,
        },
        &mut EmitState {
            fold: &mut fold,
            log: &mut log,
            events: &mut events,
            reservations: &mut reservations,
            warnings: &mut warnings,
        },
        &FixedClock(INFORMATIONAL_TS),
        pool_body(),
        &mut hooks,
    )
    .expect("the next process performs the append");
    drop(log);
    let appended = [
        before.as_slice(),
        informational_line(INFORMATIONAL_TS).as_slice(),
    ]
    .concat();
    the_next_open_converges(&fixture, &appended, "before, appended");
}

/// Gate 5's strict re-audit, rows 118 and 119: `Event.AppendInformational`'s
/// `Written` and `WrittenFull` points in error-return mode.
///
/// The tabled action is the append-error protocol with the stable-prefix
/// barrier at its reopen, and `emit` performs it: the fold is poisoned, nothing
/// but the Event group runs, and the barrier decides the outcome — `Absent`
/// for the torn line it truncates, `Present` for the complete line it syncs.
/// The next process's open proves the same prefix and replays it twice; where
/// the line is absent, its append through the handle the barrier hands out
/// lands the line.
fn an_error_at_the_informational_append_runs_the_protocol_and_the_next_open_converges(
    point: SubEffectPoint,
    outcome: &AppendOutcome,
    tag: &str,
) {
    let mut fixture = Fixture::started(tag);
    let before = fixture.log_bytes();
    fixture.arm(
        EventSite::AppendInformational,
        point,
        InjectionMode::ErrorReturn,
    );
    let error = fixture
        .emit(pool_body())
        .expect_err("the injected error fails the append");
    let failed = append_error(&error);
    assert_eq!(failed.site, EventSite::AppendInformational, "{tag}");
    assert_eq!(failed.kind, "pool_exhausted", "{tag}");
    assert_eq!(&failed.outcome, outcome, "{tag}: the barrier's answer");
    assert!(fixture.fold.is_poisoned(), "{tag}: the fold is poisoned");
    assert!(
        fixture.non_event_sites().is_empty(),
        "{tag}: nothing outside the Event group ran: {:?}",
        fixture.non_event_sites()
    );
    fixture.disarm();
    let expected = if *outcome == AppendOutcome::Present {
        [
            before.as_slice(),
            informational_line(fixture.clock.0).as_slice(),
        ]
        .concat()
    } else {
        before.clone()
    };
    let prefix = the_next_open_converges(&fixture, &expected, tag);
    if *outcome == AppendOutcome::Absent {
        let (mut log, _bytes, mut events, mut fold) = prefix.into_log_and_fold();
        let mut hooks = HarnessTopologyHooks::new(Arc::new(Mutex::new(HookHarness::new())));
        let mut reservations = Reservations::new();
        let mut warnings = Vec::new();
        emit(
            &RunIdentity {
                run_id: RUN_ID.to_owned(),
                inputs: inputs(),
                committed_first_line_sha256: None,
            },
            &mut EmitState {
                fold: &mut fold,
                log: &mut log,
                events: &mut events,
                reservations: &mut reservations,
                warnings: &mut warnings,
            },
            &FixedClock(INFORMATIONAL_TS),
            pool_body(),
            &mut hooks,
        )
        .expect("the next process appends the line the torn write lost");
        drop(log);
        let line = [
            before.as_slice(),
            informational_line(INFORMATIONAL_TS).as_slice(),
        ]
        .concat();
        the_next_open_converges(&fixture, &line, tag);
    }
}

#[test]
fn a_written_error_at_the_informational_append_is_absent_and_the_next_process_appends_the_line() {
    an_error_at_the_informational_append_runs_the_protocol_and_the_next_open_converges(
        SubEffectPoint::Written,
        &AppendOutcome::Absent,
        "informational-written-error",
    );
}

#[test]
fn a_written_full_error_at_the_informational_append_is_present_and_the_next_open_proves_it() {
    an_error_at_the_informational_append_runs_the_protocol_and_the_next_open_converges(
        SubEffectPoint::WrittenFull,
        &AppendOutcome::Present,
        "informational-written-full-error",
    );
}

// ---------------------------------------------------------------------------
// The log's open points, each killed and the next open driven over what it left
// ---------------------------------------------------------------------------

const OPEN_LOG_KILL_CHILD: &str = "engine::topology::emit::tests::open_log_kill_child";
const OPEN_LOG_PATH_ENV: &str = "UPSTROKE_TEST_OPEN_LOG_PATH";
const OPEN_LOG_POINT_ENV: &str = "UPSTROKE_TEST_OPEN_LOG_POINT";

/// Opens the log the parent names through the barrier, on the production
/// event adapter, with a kill armed at the `Event.OpenLog` point
/// `UPSTROKE_TEST_OPEN_LOG_POINT` names. The adapter exports the observation
/// before it hands the kill back. Reaching the panic means the kill did not
/// land.
#[test]
#[ignore = "spawned as a subprocess by the open-point kill witnesses"]
fn open_log_kill_child() {
    let path = PathBuf::from(std::env::var(OPEN_LOG_PATH_ENV).expect("the parent names the log"));
    let point = match std::env::var(OPEN_LOG_POINT_ENV)
        .expect("the parent names the point")
        .as_str()
    {
        "create" => SubEffectPoint::Create,
        "truncate-torn-tail" => SubEffectPoint::TruncateTornTail,
        other => panic!("`{other}` is not a kill point of `Event.OpenLog` driven here"),
    };
    let harness = Arc::new(Mutex::new(HookHarness::new()));
    harness
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .arm(
            EffectSiteId::Event(EventSite::OpenLog),
            point,
            InjectionMode::Kill,
        )
        .expect("the point supports a kill");
    let mut hooks = HarnessEventHooks::new(Arc::clone(&harness));
    let mut warnings = Vec::new();
    let opened =
        establish_stable_prefix(&path, inputs(), None, &mut warnings, &mut hooks).map(|_| ());
    panic!("the kill at `{point}` did not take this process: {opened:?}");
}
