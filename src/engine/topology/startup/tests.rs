//! The run-directory census suite — `T-RUNSTART`'s census-side rows.
//!
//! **Every fixture here is built through a funnel.** `src/engine/topology/**`
//! is a `TOPOLOGY_MODULE`: it may carry no module-level allow of a governed
//! lint, and `clippy.toml` denies `std::fs::write`, `create_dir_all`,
//! `remove_*`, `rename` and `std::os::*::fs::symlink` **in tests too**. So a
//! husk here is planted the way a creator plants one — `RunDir.CreatePublicDir`,
//! `StageMarker`, `PublishMarker`, `CreatePrivateDir`, the owner and commit
//! record pairs — and a committed log is written through the `Event` funnel.
//! Reads (`read_dir`, `read_to_string`, `symlink_metadata`, `canonicalize`) are
//! not effects and are used directly.
//!
//! One shape cannot be built under that rule and it is named where it bites:
//! [`locator_through_reparse_point_retained`].
//!
//! **Every "retained" test asserts the private target is byte-identical
//! afterwards.** "Nothing was deleted" is weaker than the packet's claim —
//! `startup_census` (iii) says the husk "is retained and reported", and a census
//! that emptied a private directory without removing it would satisfy the weak
//! reading.

// `effects::production_region` cuts a source at its FIRST `#[cfg(test)]`, and
// this file is reached only through `#[cfg(test)] mod tests;` so it has no
// attribute of its own to cut on. The marker below is redundant to the compiler
// and load-bearing to every reader that still consults the TRUNCATING region —
// the three censuses in `src/runner/container/exec.rs`;
// `effects::externally_reachable_fns` reads `effects::production_code` since
// `PR7-WRAPPERS-EMPTY-DOMAIN` — for which it makes this file's production
// region empty. It does **not** do that for the four whole-tree censuses, which
// read `effects::production_code`: that excises this marker as the configured
// item it is and scans the file in full, and what keeps this file out of their
// domain is the `#[cfg(test)] mod tests;` declaration in
// `src/engine/topology/startup.rs`. Same device, and the same limit, as
// `src/runner/container/census/tests.rs`.
#[cfg(test)]
mod this_file_is_test_only {}

use crate::runner::container::runtime::QuestionBound;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use super::{
    CensusInputs, FailedStep, Planned, RunDirCensusReport, RunDirEntry, RunDirOutcome,
    WorktreeLocked, apply, census_run_dirs, scan, scan_classified, startup_census,
};
use crate::error::UpstrokeError;
use crate::events::log::EventLog;
use crate::events::{EventBody, RunStarted};
use crate::rundir::{
    self, COMMIT_RECORD, CommitRecord, CreatingMarker, MARKER, MARKER_STAGED, OWNER_RECORD,
    OWNER_RECORD_STAGED, OwnerField, OwnerRecord, RepoKey, RetainReason, RunDirClass, RunLock,
    UnboundShape, WorktreeLock,
};
use crate::runner::container::runtime::{
    ContainerExecution, ContainerRuntime, CreatedContainer, DiscoveredContainer, ImageInspection,
    Liveness, LockProbe, RuntimeError, RuntimeOp, StopMode,
};
use crate::runner::container::{GitView, GitViewRequest};
use crate::runner::policy::{host_policy, runner_policy_sha256};
use crate::topology::effects::{
    EffectSiteId, EventSite, HookHarness, HookPhase, Injection, RunDirSite,
};
use crate::topology::events::RunnerPolicy;

// ===========================================================================
// The fixture
// ===========================================================================

const INCARNATION: &str = "01INCARNATION0000000000000";
const PID: u32 = 4242;

/// A scratch repository and a scratch authorized private root `R`.
///
/// Both live in one tree the fixture acquired, and its guard reclaims the
/// whole tree when the fixture drops, on a normal return and on an unwind.
/// The suite leaks nothing: on this project's build box a fixture leaked per
/// test is inode exhaustion, which `df -h` reports as 72% full while every
/// write fails.
struct Fixture {
    root: PathBuf,
    repo: PathBuf,
    git_dir: PathBuf,
    private_root: PathBuf,
    repo_key: RepoKey,
    /// The guard over the tree [`Fixture::new`] acquired, declared last so it
    /// drops after everything else the fixture holds.
    _tree: crate::rundir::scratch_tree::ScratchTree,
}

impl Fixture {
    /// The root was `temp_dir()/upstroke-startup-census-<name>`, one name for
    /// every process, and this opened by removing whatever tree stood there
    /// as "a previous run of this test that died before its `Drop`". The
    /// other thing that stands there is the same test in a second suite
    /// running at the same time, and the removal deleted its live fixture
    /// (`PR64-CLEANUP-003-SCRATCH-PRECLEAN`); the `Drop` that reclaimed the
    /// tree discarded its result (`PR7-SCRATCH-FIXTURE-LEAK`). `acquire`
    /// refuses an occupied root instead of emptying it, names the root with a
    /// ULID so two processes never share one, and reclaims it on drop.
    fn new(name: &str) -> Self {
        let parent = std::env::temp_dir();
        let tag = format!("startup-census-{name}");
        let tree = match crate::rundir::scratch_tree::acquire(&parent, &tag) {
            Ok(tree) => tree,
            Err(refusal) => panic!(
                "a scratch tree for `{tag}` under {}: {refusal:?}",
                parent.display()
            ),
        };
        let root = tree.path().to_path_buf();
        let hooks = &mut rundir::NoHooks;
        let repo = root.join("repo");
        let git_dir = repo.join(".git");
        let private_root = root.join("private");
        rundir::create_public_dir(&repo, hooks).expect("the scratch repository");
        rundir::create_private_dir(&git_dir, hooks).expect("the worktree git dir");
        // A repository, because a census that would reclaim a husk with a
        // marker first derives where its run's execution root would be, and
        // that derivation asks Git for the common directory.
        crate::workspace_manager::fixture::git(&repo, &["init", "-q", "-b", "main"]);
        // `runs` must exist before the proof canonicalizes it, and every
        // private half is created under it.
        rundir::create_private_dir(&private_root.join("runs"), hooks).expect("the private root");
        let private_root = fs::canonicalize(&private_root).expect("canonical private root");
        let repo_key = RepoKey::v1(&git_dir);
        Self {
            root,
            repo,
            git_dir,
            private_root,
            repo_key,
            _tree: tree,
        }
    }

    fn inputs(&self) -> CensusInputs<'_> {
        CensusInputs {
            repo_root: &self.repo,
            repo_key: &self.repo_key,
            authorized_root: &self.private_root,
            incarnation: INCARNATION,
            runtime: &UnreachableRuntime,
            liveness: &LockProbe,
            view: &NeverView,
        }
    }

    fn public(&self, run_id: &str) -> PathBuf {
        rundir::public_dir(&self.repo, run_id)
    }

    fn private(&self, run_id: &str) -> PathBuf {
        self.private_root.join("runs").join(run_id)
    }

    /// Half (b) alone, with no run of this process's own. The function
    /// [`startup_census`] calls, driven directly so a shape suite does not pay
    /// for a container census per row.
    fn run_census(&self) -> RunDirCensusReport {
        self.run_census_owning(None)
    }

    fn run_census_owning(&self, own_run: Option<&str>) -> RunDirCensusReport {
        census_run_dirs(&mut rundir::NoHooks, &self.inputs(), own_run).expect("the census runs")
    }

    /// The census, with every `RunDir` funnel call recorded on one harness.
    fn run_census_observed(&self) -> (RunDirCensusReport, HookHarness) {
        let harness = Arc::new(Mutex::new(HookHarness::new()));
        let mut hooks = rundir::HarnessHooks::new(Arc::clone(&harness));
        let report =
            census_run_dirs(&mut hooks, &self.inputs(), None).expect("the observed census runs");
        let seen = harness.lock().expect("harness").clone();
        (report, seen)
    }

    /// The census, with one `(site, phase)` armed to return `Err` on its `n`-th
    /// call and every `RunDir` funnel call still recorded on the shared
    /// harness.
    fn run_census_armed(
        &self,
        own_run: Option<&str>,
        armed: (RunDirSite, HookPhase, usize),
    ) -> (RunDirCensusReport, HookHarness) {
        let harness = Arc::new(Mutex::new(HookHarness::new()));
        let mut hooks = ArmedRunDir::new(Arc::clone(&harness), armed);
        let report = census_run_dirs(&mut hooks, &self.inputs(), own_run)
            .expect("a funnel that refuses is an outcome, not the census's error");
        let seen = harness.lock().expect("harness").clone();
        (report, seen)
    }

    /// The worktree lock this repository's write commands hold.
    ///
    /// `acquire_in` rather than `acquire`: the public convenience API opens a
    /// [`crate::workspace::Workspace`], which shells out to git, and a topology
    /// module may not name `std::process::Command` to build a repository for it
    /// to open.
    fn worktree_lock(&self) -> WorktreeLock {
        WorktreeLock::acquire_in(&self.repo, &self.git_dir).expect("the worktree lock")
    }
}

// ---------------------------------------------------------------------------
// A funnel that refuses
// ---------------------------------------------------------------------------

/// A [`rundir::RunDirHooks`] that records into the shared [`HookHarness`] and
/// returns [`Injection::Error`] at one `(site, phase)`, on one nominated call.
///
/// Module-local because `HookHarness::arm` takes a [`SubEffectPoint`] and
/// `hook()` answers `Proceed` to `Before`/`After` unconditionally, so a
/// `RunDir` site's two phases are not armable through it. The recording still
/// goes to the shared harness, so an armed census contributes to the same
/// coverage evidence an unarmed one does.
///
/// The **nth** call is what makes it usable in a census over many directories:
/// `RunDir.RemovePublicHusk` runs for every reclaim, and a test that wants one
/// of them to refuse needs to say which. Run ids sort ascending, so "the first
/// call" is the first directory in run-id order that reaches the site.
struct ArmedRunDir {
    harness: Arc<Mutex<HookHarness>>,
    site: RunDirSite,
    phase: HookPhase,
    nth: usize,
    seen: usize,
}

impl ArmedRunDir {
    fn new(
        harness: Arc<Mutex<HookHarness>>,
        (site, phase, nth): (RunDirSite, HookPhase, usize),
    ) -> Self {
        Self {
            harness,
            site,
            phase,
            nth,
            seen: 0,
        }
    }
}

impl rundir::RunDirHooks for ArmedRunDir {
    fn hook(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        self.harness
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .hook(site, phase);
        if site != EffectSiteId::RunDir(self.site) || phase != self.phase {
            return Injection::Proceed;
        }
        self.seen += 1;
        if self.seen == self.nth {
            Injection::Error
        } else {
            Injection::Proceed
        }
    }
}

// ---------------------------------------------------------------------------
// Planting a husk, prefix by prefix
// ---------------------------------------------------------------------------

/// A husk under construction, at whichever publication prefix a test stops at.
struct Husk<'a> {
    fixture: &'a Fixture,
    run_id: String,
    marker: CreatingMarker,
    owner: OwnerRecord,
}

impl<'a> Husk<'a> {
    /// P0: the bare public directory, and the records the later prefixes will
    /// publish.
    fn at_p0(fixture: &'a Fixture, run_id: &str) -> Self {
        rundir::create_public_dir(&fixture.public(run_id), &mut rundir::NoHooks)
            .expect("P0: the public directory");
        let policy = host_policy();
        let marker = CreatingMarker {
            run_id: run_id.to_owned(),
            repo_key: fixture.repo_key.as_str().to_owned(),
            private_dir: fixture.private(run_id).to_string_lossy().into_owned(),
            incarnation: INCARNATION.to_owned(),
            pid: PID,
            runner_policy_sha256: runner_policy_sha256(&policy),
        };
        let owner = OwnerRecord {
            run_id: run_id.to_owned(),
            repo_key: fixture.repo_key.as_str().to_owned(),
            public_dir: fs::canonicalize(fixture.public(run_id))
                .expect("canonical public dir")
                .to_string_lossy()
                .into_owned(),
            incarnation: INCARNATION.to_owned(),
            runner: policy,
        };
        Self {
            fixture,
            run_id: run_id.to_owned(),
            marker,
            owner,
        }
    }

    fn public(&self) -> PathBuf {
        self.fixture.public(&self.run_id)
    }

    fn private(&self) -> PathBuf {
        self.fixture.private(&self.run_id)
    }

    /// P1a: `.creating.tmp`.
    fn stage_marker(self) -> Self {
        rundir::stage_marker(&self.public(), &self.marker, &mut rundir::NoHooks)
            .expect("P1a: the staged marker");
        self
    }

    /// P1b: the rename onto `.creating`.
    fn publish_marker(self) -> Self {
        rundir::publish_marker(&self.public(), &mut rundir::NoHooks).expect("P1b: the marker");
        self
    }

    /// P3a, first window: the private directory, with no owner record at all.
    fn create_private(self) -> Self {
        rundir::create_private_dir(&self.private(), &mut rundir::NoHooks)
            .expect("P3a: the private directory");
        self
    }

    /// P3a, second window: `owner.json.tmp` staged and not yet published.
    fn stage_owner(self) -> Self {
        rundir::stage_owner_record(&self.private(), &self.owner, &mut rundir::NoHooks)
            .expect("P3a: the staged owner record");
        self
    }

    /// P3b: the reciprocal owner record.
    fn publish_owner(self) -> Self {
        let private = self.private();
        rundir::stage_owner_record(&private, &self.owner, &mut rundir::NoHooks)
            .expect("P3b: the staged owner record");
        rundir::publish_owner_record(&private, &mut rundir::NoHooks)
            .expect("P3b: the owner record");
        self
    }

    /// P3b, after the owner record: the private skeleton directories.
    fn create_skeleton(self) -> Self {
        rundir::create_private_skeleton(&self.private(), &mut rundir::NoHooks)
            .expect("P3b: the private skeleton");
        self
    }

    /// P5b: the private commit record — the one deletion boundary.
    fn publish_commit_record(self) -> Self {
        let private = self.private();
        let record = CommitRecord {
            run_id: self.run_id.clone(),
            repo_key: self.fixture.repo_key.as_str().to_owned(),
            public_dir: self.owner.public_dir.clone(),
            incarnation: INCARNATION.to_owned(),
            run_started_sha256: "sha256:0000000000000000".to_owned(),
        };
        rundir::stage_commit_record(&private, &record, &mut rundir::NoHooks)
            .expect("P5a: the staged commit record");
        rundir::publish_commit_record(&private, &mut rundir::NoHooks)
            .expect("P5b: the commit record");
        self
    }

    /// P5: run-scoped content in the public half, so a marker-less husk is
    /// "carrying run-scoped content" rather than bare.
    fn write_plan(self) -> Self {
        rundir::write_plan(&self.public(), b"{\"tasks\":[]}\n", &mut rundir::NoHooks)
            .expect("P5: the frozen plan");
        self
    }

    /// P6: `events.jsonl` with a valid committed first line.
    ///
    /// Written through `Event.LegacyOpenLog`/`Event.LegacyAppend` because
    /// `classify_run_dir` is deliberately schema-agnostic — "a schema-4 log must
    /// classify through the same call as a schema-1 one" — so a legacy committed
    /// line is the cheapest *and* the more demanding fixture: it proves the
    /// census reads the header rather than a schema-4 event type.
    fn commit_log(self) -> Self {
        append_line(
            &self.public().join(rundir::EVENT_LOG),
            run_started(&self.run_id),
        );
        self
    }

    /// A public log that exists and whose first line is **not** a valid
    /// `run_started` — the hostile downgrade of `T-RUNSTART`'s boundary, "a
    /// committed run whose public first line was corrupted, truncated, or
    /// removed".
    fn corrupt_log(self) -> Self {
        append_line(
            &self.public().join(rundir::EVENT_LOG),
            EventBody::DeferWaitElapsed {
                data: crate::events::DeferWaitElapsed {
                    waited: std::time::Duration::from_millis(1),
                    round: 1,
                },
            },
        );
        self
    }
}

/// Append one legacy event to `path`, creating it. The `Event` funnel is the
/// only writer of a log in this tree, and it takes a path.
fn append_line(path: &Path, body: EventBody) {
    let mut warnings = Vec::new();
    let mut log =
        EventLog::open(EventSite::LegacyOpenLog, path, &mut warnings).expect("the log opens");
    log.append(EventSite::LegacyAppend, body).expect("the line");
}

fn run_started(run_id: &str) -> EventBody {
    EventBody::RunStarted {
        data: Box::new(RunStarted {
            schema: 3,
            upstroke_version: "0.1.0".to_owned(),
            run_id: run_id.to_owned(),
            branch: "main".to_owned(),
            base_sha: "0".repeat(40),
            plan_path: "PLAN.md".to_owned(),
            config_path: None,
            plan_hash: "sha256:00".to_owned(),
            normalized_plan_digest: None,
            private_dir: String::new(),
            gates: Vec::new(),
            gates_from_config: false,
            interaction_mode: "headless".to_owned(),
            chains: Vec::new(),
            effort_policy: None,
            gate_cmds: None,
            reviews: None,
        }),
    }
}

fn another_policy() -> RunnerPolicy {
    let mut policy = host_policy();
    policy.credential_volumes = Some(BTreeMap::from([(
        "claude-code".to_owned(),
        "upstroke-creds".to_owned(),
    )]));
    policy
}

// ---------------------------------------------------------------------------
// Reading the disk back
// ---------------------------------------------------------------------------

/// Every file under `root`, by relative path, with its bytes.
///
/// The comparison a "retained" test makes. Byte-identity, not existence: a
/// census that truncated `owner.json` to nothing would leave the directory
/// present and every weaker assertion green.
fn tree_bytes(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if let Ok(bytes) = fs::read(&path) {
                out.insert(
                    path.strip_prefix(root).unwrap_or(&path).to_path_buf(),
                    bytes,
                );
            }
        }
    }
    out
}

fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// The single entry a one-directory census produced.
fn only(report: &RunDirCensusReport) -> &RunDirEntry {
    assert_eq!(
        report.entries().len(),
        1,
        "this fixture plants one run directory: {:#?}",
        report.entries()
    );
    &report.entries()[0]
}

/// Assert one husk was retained for `reason`, reported, and left byte-identical.
///
/// Every "retained" row of `T-RUNSTART` makes the same four claims, so they are
/// made in one place: a suite that spelled them out per test would drift, and
/// the fourth — byte-identity — is the one an implementation is most likely to
/// satisfy accidentally and then stop satisfying.
fn assert_retained(fixture: &Fixture, run_id: &str, expected: &RetainReason) {
    let private = fixture.private(run_id);
    let before = tree_bytes(&private);
    assert!(
        !before.is_empty(),
        "the fixture must plant a private half with content, or byte-identity proves nothing"
    );
    let report = fixture.run_census();
    let entry = only(&report);

    assert_eq!(
        entry.retain_reason(),
        Some(expected),
        "retained for the wrong reason: {}",
        entry.describe()
    );
    assert_eq!(entry.run_id, run_id);
    assert_eq!(
        entry.public,
        fixture.public(run_id),
        "the report must locate the husk"
    );
    assert_eq!(
        report.retained().len(),
        1,
        "the census must report it as retained"
    );
    assert!(
        !entry.outcome.reclaimed_anything(),
        "nothing may be reclaimed for {expected:?}"
    );
    assert!(
        exists(&fixture.public(run_id)),
        "the public half is retained too: only the deferred `runs prune` removes a retained husk"
    );
    assert_eq!(
        tree_bytes(&private),
        before,
        "the private target must be byte-identical afterwards"
    );
}

/// `locator_through_reparse_point_retained`.
///
/// **This lane cannot plant the link.** `clippy.toml` denies
/// `std::os::unix::fs::symlink`, `std::os::windows::fs::symlink_dir` and
/// `std::fs::soft_link`, and `src/engine/topology/**` may carry no module-level
/// allow of a governed lint, so a real reparse point on a locator chain is not
/// constructible in this module — in a test or anywhere else. The detection
/// itself is measured in `src/rundir.rs`'s `proof_cases`, whose "locator through
/// a reparse point" case plants a POSIX symlink or a Windows **junction**
/// through the module allow a funnel module carries.
///
/// So what is measured here is the half this lane owns: given that answer, the
/// census retains, reports the reason, and **executes no `RunDir` funnel at
/// all** while a real private half sits on disk. The last is the strong form of
/// "nothing private is deleted on … reparse-point checks alone": not "the
/// deletion did not happen" but "there is no funnel call on this path".
#[test]
fn locator_through_reparse_point_retained() {
    let fixture = Fixture::new("reparse");
    let run_id = "01REPARSE00000000000000000";
    let husk = Husk::at_p0(&fixture, run_id)
        .stage_marker()
        .publish_marker()
        .create_private()
        .publish_owner();
    let private = husk.private();
    let before = tree_bytes(&private);
    assert!(!before.is_empty());

    let component = fixture.private_root.join("runs").join("linked");
    let reason = RetainReason::LocatorThroughReparsePoint {
        component: component.clone(),
    };

    let harness = Arc::new(Mutex::new(HookHarness::new()));
    let mut hooks = rundir::HarnessHooks::new(Arc::clone(&harness));
    // `apply` returns a `RunDirOutcome` and not a `Result`: "retaining performs
    // no effect" is now a property of the signature, so there is no `Ok` left to
    // assert.
    let outcome = apply(&mut hooks, &husk.public(), Planned::Retain(reason.clone()));

    assert_eq!(outcome, RunDirOutcome::Retained(reason));
    assert_eq!(
        harness.lock().expect("harness").executions(),
        0,
        "the retain arm reaches no funnel, so nothing can be deleted by it"
    );
    assert_eq!(
        tree_bytes(&private),
        before,
        "the private target must be byte-identical afterwards"
    );
    assert!(exists(&husk.public()));
}

// ===========================================================================
// Doubles for half (a)
// ===========================================================================

/// A runtime that cannot be reached.
///
/// `discover_by_label` proceeds without one when the intent namespace is empty:
/// "the runtime is required only when an intent exists or a labeled container is
/// discoverable". Every fixture here has an empty `<R>/containers`, so half (a)
/// is a read-only scan that reclaims nothing — which is exactly what a
/// run-directory suite wants from it.
#[derive(Debug)]
struct UnreachableRuntime;

fn unreachable_for(operation: RuntimeOp) -> RuntimeError {
    RuntimeError::Unreachable {
        operation,
        detail: "no container runtime in this test".to_owned(),
    }
}

impl ContainerRuntime for UnreachableRuntime {
    fn probe(&self) -> Result<(), RuntimeError> {
        Err(unreachable_for(RuntimeOp::Probe))
    }

    fn image_by_reference(&self, _: &str) -> Result<Option<ImageInspection>, RuntimeError> {
        Err(unreachable_for(RuntimeOp::InspectImageByReference))
    }

    fn image_by_id(&self, _: &str) -> Result<Option<ImageInspection>, RuntimeError> {
        Err(unreachable_for(RuntimeOp::InspectImageById))
    }

    fn volume_present(&self, _: &str) -> Result<bool, RuntimeError> {
        Err(unreachable_for(RuntimeOp::InspectVolume))
    }

    fn containers_with_label(
        &self,
        _: &str,
        _: &str,
    ) -> Result<Vec<DiscoveredContainer>, RuntimeError> {
        Err(unreachable_for(RuntimeOp::ListByLabel))
    }

    fn observe(&self, _: &str, _: QuestionBound<'_>) -> Result<Liveness, RuntimeError> {
        Err(unreachable_for(RuntimeOp::Observe))
    }

    fn collect(&self, _: &str) -> Result<ContainerExecution, RuntimeError> {
        Err(unreachable_for(RuntimeOp::Collect))
    }

    fn create(
        &self,
        _: crate::runner::container::CoveredCreate<'_>,
    ) -> Result<CreatedContainer, RuntimeError> {
        Err(unreachable_for(RuntimeOp::Create))
    }

    fn start(&self, _: crate::runner::container::CoveredStart<'_>) -> Result<(), RuntimeError> {
        Err(unreachable_for(RuntimeOp::Start))
    }

    fn stop(
        &self,
        _: &str,
        _: StopMode,
    ) -> Result<crate::runner::container::runtime::Settled, RuntimeError> {
        Err(unreachable_for(RuntimeOp::Stop))
    }

    fn remove(&self, _: &str) -> Result<crate::runner::container::runtime::Settled, RuntimeError> {
        Err(unreachable_for(RuntimeOp::Remove))
    }
}

/// A runtime that is reached and refuses the listing.
///
/// The other side of `proceeds_without`: an unreachable runtime lets a census
/// with no intents proceed, a runtime that *answers* and will not list does not.
#[derive(Debug)]
struct RefusingRuntime;

impl ContainerRuntime for RefusingRuntime {
    fn probe(&self) -> Result<(), RuntimeError> {
        Ok(())
    }

    fn image_by_reference(&self, _: &str) -> Result<Option<ImageInspection>, RuntimeError> {
        Ok(None)
    }

    fn image_by_id(&self, _: &str) -> Result<Option<ImageInspection>, RuntimeError> {
        Ok(None)
    }

    fn volume_present(&self, _: &str) -> Result<bool, RuntimeError> {
        Ok(false)
    }

    fn containers_with_label(
        &self,
        _: &str,
        _: &str,
    ) -> Result<Vec<DiscoveredContainer>, RuntimeError> {
        Err(RuntimeError::Failed {
            operation: RuntimeOp::ListByLabel,
            detail: "the daemon answered and refused the listing".to_owned(),
        })
    }

    fn observe(&self, _: &str, _: QuestionBound<'_>) -> Result<Liveness, RuntimeError> {
        Err(unreachable_for(RuntimeOp::Observe))
    }

    fn collect(&self, _: &str) -> Result<ContainerExecution, RuntimeError> {
        Err(unreachable_for(RuntimeOp::Collect))
    }

    fn create(
        &self,
        _: crate::runner::container::CoveredCreate<'_>,
    ) -> Result<CreatedContainer, RuntimeError> {
        Err(unreachable_for(RuntimeOp::Create))
    }

    fn start(&self, _: crate::runner::container::CoveredStart<'_>) -> Result<(), RuntimeError> {
        Err(unreachable_for(RuntimeOp::Start))
    }

    fn stop(
        &self,
        _: &str,
        _: StopMode,
    ) -> Result<crate::runner::container::runtime::Settled, RuntimeError> {
        Err(unreachable_for(RuntimeOp::Stop))
    }

    fn remove(&self, _: &str) -> Result<crate::runner::container::runtime::Settled, RuntimeError> {
        Err(unreachable_for(RuntimeOp::Remove))
    }
}

/// A Git view seam that must never be asked for anything: no fixture here plants
/// an orphan view, so a call is a fixture that stopped matching its own claim.
#[derive(Debug)]
struct NeverView;

impl GitView for NeverView {
    fn materialize(&self, _: &GitViewRequest) -> Result<PathBuf, UpstrokeError> {
        panic!("no fixture in this suite has a Git view");
    }

    fn discard(&self, _: &Path) -> Result<(), UpstrokeError> {
        panic!("no fixture in this suite has a Git view");
    }
}

/// The run-directory funnels' production adapter with an error returned at one
/// `(site, phase)`, recording into a harness whose export names this test.
///
/// [`ArmedRunDir`] records into a bare harness that no export reads; the four
/// witnesses below are cited by the sequential registry, whose merge check needs
/// their own observation records to hold the coordinate.
struct ExportedErrorAt {
    inner: rundir::HarnessHooks,
    at: (EffectSiteId, HookPhase),
}

impl ExportedErrorAt {
    fn new(at: (EffectSiteId, HookPhase)) -> Self {
        Self {
            inner: rundir::HarnessHooks::new(Arc::new(Mutex::new(HookHarness::new()))),
            at,
        }
    }

    fn observed(&self) -> HookHarness {
        self.inner
            .harness()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl rundir::RunDirHooks for ExportedErrorAt {
    fn hook(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        let answered = self.inner.hook(site, phase);
        if (site, phase) == self.at {
            Injection::Error
        } else {
            answered
        }
    }

    fn durability_ledger(&self) -> crate::util::DurabilityLedger {
        self.inner.durability_ledger()
    }
}

// ===========================================================================
// CLAIMS-cited census recovery tests
// ===========================================================================

/// The husk a creator leaves when it dies after publishing its owner record: the
/// marker published, `run.lock` taken at P2 and released by the death, the
/// private half created and the owner record published. The lock file is part
/// of that prefix, so the census reads it through `rundir::is_running`'s
/// existing-but-unheld branch, as it would read a real husk.
fn husk_its_creator_left_after_taking_the_run_lock<'a>(
    fixture: &'a Fixture,
    run_id: &str,
) -> Husk<'a> {
    let husk = Husk::at_p0(fixture, run_id).stage_marker().publish_marker();
    let lock = RunLock::acquire(&husk.public()).expect("P2: the run lock");
    let husk = husk.create_private().publish_owner();
    drop(lock);
    assert!(
        exists(&husk.public().join("run.lock")),
        "the lock file the creation took stands, unheld"
    );
    husk
}

/// Gate 5's audit, row 87: `RunDir.RemovePrivateHusk`/before, recovered.
///
/// The census that refuses at the private removal's before phase keeps the
/// whole husk and says so (see
/// `faults_and_order::a_husk_whose_private_half_cannot_be_removed_is_reported_and_the_census_continues`);
/// what that prefix is owed is the
/// **next** census, which the committed tests never ran. It reclaims the husk
/// through the proof-token funnel, private half first, then the public
/// directory with the marker last. No event log is involved.
#[test]
fn a_husk_whose_private_half_refused_removal_is_reclaimed_by_the_next_census_private_half_first() {
    let fixture = Fixture::new("private-refused-then-reclaimed");
    let husk =
        husk_its_creator_left_after_taking_the_run_lock(&fixture, "01PRIVREFUSED0000000000000");
    let private = tree_bytes(&husk.private());
    assert!(!private.is_empty());

    let site = EffectSiteId::RunDir(RunDirSite::RemovePrivateHusk);
    let mut refusing = ExportedErrorAt::new((site, HookPhase::Before));
    let first = census_run_dirs(&mut refusing, &fixture.inputs(), None)
        .expect("a funnel that refuses is an outcome, not the census's error");
    assert!(
        refusing.observed().observed(site, HookPhase::Before),
        "the refusal came at the private removal's before phase"
    );
    drop(refusing);
    assert!(
        matches!(
            only(&first).outcome,
            RunDirOutcome::Unreclaimable {
                step: FailedStep::PrivateHalf,
                ..
            }
        ),
        "{:?}",
        only(&first).outcome
    );
    assert!(exists(&husk.public().join(MARKER)), "the locator is kept");
    assert_eq!(
        tree_bytes(&husk.private()),
        private,
        "the refusal came before the removal"
    );

    let (second, seen) = fixture.run_census_observed();
    assert_eq!(only(&second).outcome, RunDirOutcome::ReclaimedBothHalves);
    assert!(!exists(&husk.private()), "the private half is gone");
    assert!(!exists(&husk.public()), "the public half is gone");
    let order: Vec<EffectSiteId> = seen
        .coverage()
        .iter()
        .filter(|seen| seen.phase == HookPhase::After)
        .map(|seen| seen.site)
        .collect();
    assert_eq!(
        order,
        vec![site, EffectSiteId::RunDir(RunDirSite::RemovePublicHusk)],
        "the next census removes the private half through the proof-token funnel, then the \
         public directory"
    );
}

/// Gate 5's audit, row 90: `RunDir.RemovePublicHusk`/after, recovered.
///
/// A census whose public removal completed and then returned an error leaves
/// the husk gone: its runs entry is removed with it. What that prefix is owed is
/// a later census that finds nothing to do, which no committed test ran over a
/// runs directory a removal emptied. No event log is involved.
#[test]
fn a_husk_whose_public_removal_erred_after_completing_is_gone_for_the_next_census() {
    let fixture = Fixture::new("public-removed-then-erred");
    let run_id = "01PUBREMOVED00000000000000";
    let husk = husk_its_creator_left_after_taking_the_run_lock(&fixture, run_id);

    let site = EffectSiteId::RunDir(RunDirSite::RemovePublicHusk);
    let mut erring = ExportedErrorAt::new((site, HookPhase::After));
    let first = census_run_dirs(&mut erring, &fixture.inputs(), None)
        .expect("a funnel that refuses is an outcome, not the census's error");
    assert!(
        erring.observed().observed(site, HookPhase::After),
        "the error came at the public removal's after phase"
    );
    drop(erring);
    assert!(
        matches!(
            only(&first).outcome,
            RunDirOutcome::Unreclaimable {
                step: FailedStep::PublicHalfAfterPrivate,
                ..
            }
        ),
        "{:?}",
        only(&first).outcome
    );
    assert!(
        !exists(&husk.private()) && !exists(&husk.public()),
        "both halves are gone: the public removal ran before its after phase erred"
    );

    let (second, seen) = fixture.run_census_observed();
    assert!(
        second.of(run_id).is_none() && second.entries().is_empty(),
        "the next census has no entry for the removed husk: {:?}",
        second.entries()
    );
    assert!(
        !seen
            .coverage()
            .iter()
            .any(|observation| matches!(observation.site, EffectSiteId::RunDir(_))),
        "and executes no run-directory funnel: {:?}",
        seen.coverage()
    );
}

/// Gate 5's audit, rows 69 and 129: the creation prefix P2, the marker
/// published and the run lock taken, with the private half not yet created.
///
/// A process that dies there leaves `run.lock` on disk, unheld, and
/// `rundir::is_running` answers an existing unheld lock file on a different
/// branch from an absent one. `marker_with_absent_private_target_reclaims_public_only`
/// plants no lock file, so it does not reach that branch (review round 4 of the
/// gate report: a mutation making the unheld-file branch answer "running" left it
/// green). Each witness takes the lock through its funnel and leaves it released
/// on disk: after an error at `Lock.AcquireRun`'s after phase (row 129), and
/// after the lock was held and an error came at `RunDir.CreatePrivateDir`'s
/// before phase (row 69). The census then reclaims the husk public-only.
fn a_creation_prefix_with_a_released_run_lock_is_reclaimed_public_only(
    run_id: &str,
    construct: impl FnOnce(&Husk<'_>) -> HookHarness,
    coordinate: (EffectSiteId, HookPhase),
) {
    let fixture = Fixture::new(run_id);
    let husk = Husk::at_p0(&fixture, run_id)
        .stage_marker()
        .publish_marker();
    let seen = construct(&husk);
    assert!(
        seen.observed(coordinate.0, coordinate.1),
        "the prefix ends at `{}` ({})",
        coordinate.0,
        coordinate.1
    );
    assert!(
        exists(&husk.public().join("run.lock")),
        "the lock file the creation took stands"
    );
    assert!(!exists(&husk.private()), "and no private half was created");

    let report = fixture.run_census();
    assert_eq!(
        only(&report).outcome,
        RunDirOutcome::ReclaimedPublicOnly(UnboundShape::TargetAbsent)
    );
    assert!(!exists(&husk.public()));
}

#[test]
fn a_run_lock_whose_acquisition_erred_after_taking_it_leaves_a_husk_the_census_reclaims_public_only()
 {
    let coordinate = (
        EffectSiteId::Lock(crate::topology::effects::LockSite::AcquireRun),
        HookPhase::After,
    );
    a_creation_prefix_with_a_released_run_lock_is_reclaimed_public_only(
        "01RUNLOCKAFTER000000000000",
        |husk| {
            let mut erring = ExportedErrorAt::new(coordinate);
            assert!(
                RunLock::acquire_hooked(&husk.public(), &mut erring).is_err(),
                "the acquisition returns the injected error"
            );
            erring.observed()
        },
        coordinate,
    );
}

#[test]
fn a_creation_stopped_before_its_private_half_leaves_a_released_run_lock_the_census_reclaims_public_only()
 {
    let coordinate = (
        EffectSiteId::RunDir(RunDirSite::CreatePrivateDir),
        HookPhase::Before,
    );
    a_creation_prefix_with_a_released_run_lock_is_reclaimed_public_only(
        "01PRIVATEBEFORE00000000000",
        |husk| {
            let lock = RunLock::acquire(&husk.public()).expect("P2: the run lock");
            let mut erring = ExportedErrorAt::new(coordinate);
            assert!(
                rundir::create_private_dir(&husk.private(), &mut erring).is_err(),
                "the private half's creation returns the injected error"
            );
            drop(lock);
            erring.observed()
        },
        coordinate,
    );
}

#[cfg(test)]
mod execution_roots;
use execution_roots::root_at_the_husks_path;
#[cfg(test)]
mod faults_and_order;
#[cfg(test)]
mod reclaim_and_retain;
