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
//!
//! The coverage registry and the subprocess witnesses in `rundir::scratch_tree`
//! name tests by their full paths. Their entry points stay here even when a
//! child module owns the scenario.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::*;
use crate::engine::topology::identity::{AttemptIdentities, ReservationKind};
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
use crate::rundir::{
    CommitRecord, CommitRecordPresence, RunDirClass, RunDirHooks, RunPaths, classify_run_dir,
    commit_record_after_error, publish_commit_record, stage_commit_record,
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

use self::kills::an_error_at_the_informational_append_runs_the_protocol_and_the_next_open_converges;
use self::scratch_guard::{Scratch, confirmed_absent, confirmed_present};

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

const RUN_ID: &str = "01KZTPR7D00000000000000001";
const INCARNATION: &str = "01KZTPR7D0000000000000000A";
const NORMALIZED_DIGEST: &str =
    "sha256:9999999999999999999999999999999999999999999999999999999999999999";
const AAY: TaskKey = TaskKey(0);

/// The gate timeout the fixture builds.
const LOSSY_CONSTRUCTED: Duration = Duration::from_micros(60_000_123);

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
    /// into a failed reclaim, which `OwnedTree`'s `Drop` raises.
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
    durability::run_append_error_with_failed_prefix_sync_reports_undetermined_without_effects();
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
    protocol::run_a_refusal_before_the_append_was_entered_does_not_run_the_protocol();
}

// ---------------------------------------------------------------------------
// The scratch guard itself
//
// Everything above owns a run-directory tree for the length of one test. The
// two tests below measure reclaim on both exits and an unwinding failure with
// no observer on the slot. The other tests in `scratch_guard` cover the rest
// (that a root is taken rather than found, that a creation which fails part-way
// still leaves a guard over what it did create, that a failed reclaim is
// reported on the normal path and suppressed on the unwinding one, and that an
// absence claim is proof rather than a stat that declined to answer).
// ---------------------------------------------------------------------------

/// The guard reclaims on an unwind as well as on a normal return.
///
/// A fixture that reclaimed at the end of its body leaks its tree on exactly
/// the runs that matter — the failing ones — and a suite that leaks a directory
/// per failing fixture is how a build box exhausts its inodes while `df` still
/// reports free space.
#[test]
fn a_guard_reclaims_on_an_unwind_as_well_as_on_a_normal_return() {
    scratch_guard::run_a_guard_reclaims_on_an_unwind_as_well_as_on_a_normal_return();
}

/// An **ordinary** fixture's unwinding reclaim failure still reports, with
/// nobody holding its slot.
///
/// `PR78-EMIT-UNWIND-REPORT-LOST`. The suppressed arm used to put its line in
/// the fixture's own `ParkedSlot` and nowhere else. Every `Scratch` owns that
/// slot, and an ordinary fixture is the only thing holding it — so the slot died
/// with the owner and the leak was silent. It read as covered because the two
/// injected witnesses clone the slot out first, which is precisely the shape no
/// real fixture has.
///
/// So this witness takes **no** `parked()` clone. It relies on the channel every
/// fixture has, the scratch subsystem's own fallible reporter
/// [`crate::rundir::scratch_tree::report_reclaim_failure`].
/// Three things are measured — the process did not abort, the payload that
/// comes back is still the closure's own, and the refused tree really was
/// left on disk for the outer guard to take.
///
/// That the line reaches **stderr** is not assertable from here: redirecting
/// fd 2 needs `unsafe`, and a subprocess needs `Command`, which a
/// `TOPOLOGY_MODULE` may not name. Nor is it assertable from any branch of
/// the guard — the `Report::Reported { delivered }` record is written by the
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
    scratch_guard::run_an_unwinding_reclaim_failure_reports_with_no_observer_on_the_slot();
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

/// Reopens the parent's started run through the barrier, as a fresh process
/// does, and emits one `pool_exhausted` with a kill armed at the coordinate
/// `UPSTROKE_TEST_INFORMATIONAL_COORDINATE` names. Reaching the panic means the
/// kill did not land.
#[test]
#[ignore = "spawned as a subprocess by the informational append kill witnesses"]
fn informational_append_kill_child() {
    let path = PathBuf::from(
        crate::util::test_ambient::env_var(INFORMATIONAL_LOG_ENV)
            .expect("the parent names the run's log"),
    );
    let coordinate = crate::util::test_ambient::env_var(INFORMATIONAL_COORDINATE_ENV)
        .expect("the parent names the coordinate");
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

/// Gate 5's strict re-audit, row 115: `Event.AppendInformational` before.
///
/// Nothing of the line is written, and the tabled action is the site's own
/// before-phase action from that prefix: the next process's barrier proves
/// the run as it was, and the append performed through the handle it hands out
/// lands exactly the line the dead process never wrote.
#[test]
fn a_kill_before_the_informational_append_leaves_the_prefix_and_the_next_process_appends_the_line()
{
    kills::run_a_kill_before_the_informational_append_leaves_the_prefix_and_the_next_process_appends_the_line();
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
    let path = PathBuf::from(
        crate::util::test_ambient::env_var(OPEN_LOG_PATH_ENV).expect("the parent names the log"),
    );
    let point = match crate::util::test_ambient::env_var(OPEN_LOG_POINT_ENV)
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
