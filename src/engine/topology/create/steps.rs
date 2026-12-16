//! The P0–P8 witnesses.
//!
//! Field privacy is the enforcement: nothing outside this module can name a
//! field, so nothing outside it can build a witness, and every constructor takes
//! its predecessor by value so nothing can build one out of order or build two
//! from one. None derives `Clone`, `Copy` or `Default`.
//!
//! Each also has an `abort`, which takes the witness **by value** and moves the
//! run lock into the [`Aborted`]. Taking it by value is what makes a witness
//! unusable after the step that failed, and moving the lock is what lets
//! cleanup release it through `Lock.Release` before it removes the directory
//! `run.lock` lives in — on Windows an open handle without `FILE_SHARE_DELETE`
//! refuses that unlink outright.

use super::{
    Aborted, CommitRecord, EventLog, OwnerRecord, PreLockChecked, Prefix, RepoKey, RootClaim,
    RunLock, RunPaths, RunStarted4, TopologyEvent, TopologyFold, TopologyLine, UpstrokeError,
};

/// What every prefix from P0 on carries unchanged.
#[derive(Debug)]
pub struct Facts {
    checked: PreLockChecked,
    paths: RunPaths,
    repo_key: RepoKey,
}

impl Facts {
    pub(super) fn checked(&self) -> &PreLockChecked {
        &self.checked
    }

    pub(super) fn paths(&self) -> &RunPaths {
        &self.paths
    }

    pub(super) fn repo_key(&self) -> &RepoKey {
        &self.repo_key
    }

    fn abort(
        self,
        reached: Prefix,
        lock: Option<RunLock>,
        root: RootClaim,
        error: UpstrokeError,
    ) -> Box<Aborted> {
        Box::new(Aborted {
            reached,
            run_id: self.checked.run_id().to_owned(),
            private_root: self.checked.private_root().to_path_buf(),
            paths: self.paths,
            lock,
            repo_key: self.repo_key,
            root,
            error,
        })
    }
}

/// P0 — the public run directory exists, **bare**.
#[derive(Debug)]
pub struct PublicDirCreated {
    facts: Facts,
}

impl PublicDirCreated {
    /// The one place a [`Facts`] comes into existence, and it consumes the
    /// pre-lock witness.
    pub(super) fn new(checked: PreLockChecked, paths: RunPaths, repo_key: RepoKey) -> Self {
        Self {
            facts: Facts {
                checked,
                paths,
                repo_key,
            },
        }
    }

    pub(super) fn facts(&self) -> &Facts {
        &self.facts
    }

    pub(super) fn abort(self, reached: Prefix, error: UpstrokeError) -> Box<Aborted> {
        self.facts
            .abort(reached, None, RootClaim::NotCreated, error)
    }
}

/// P1 — `.creating` published.
#[derive(Debug)]
pub struct MarkerPublished {
    facts: Facts,
}

impl MarkerPublished {
    pub(super) fn new(previous: PublicDirCreated) -> Self {
        Self {
            facts: previous.facts,
        }
    }

    pub(super) fn facts(&self) -> &Facts {
        &self.facts
    }

    pub(super) fn abort(self, reached: Prefix, error: UpstrokeError) -> Box<Aborted> {
        self.facts
            .abort(reached, None, RootClaim::NotCreated, error)
    }
}

/// P2 — `run.lock` held by this process.
#[derive(Debug)]
pub struct RunLockHeld {
    facts: Facts,
    lock: RunLock,
}

impl RunLockHeld {
    pub(super) fn new(previous: MarkerPublished, lock: RunLock) -> Self {
        Self {
            facts: previous.facts,
            lock,
        }
    }

    pub(super) fn facts(&self) -> &Facts {
        &self.facts
    }

    pub(super) fn abort(self, reached: Prefix, error: UpstrokeError) -> Box<Aborted> {
        self.facts
            .abort(reached, Some(self.lock), RootClaim::NotCreated, error)
    }
}

/// P3a — the private directory exists, with no owner record.
#[derive(Debug)]
pub struct PrivateDirCreated {
    facts: Facts,
    lock: RunLock,
}

impl PrivateDirCreated {
    pub(super) fn new(previous: RunLockHeld) -> Self {
        Self {
            facts: previous.facts,
            lock: previous.lock,
        }
    }

    pub(super) fn facts(&self) -> &Facts {
        &self.facts
    }

    pub(super) fn abort(self, reached: Prefix, error: UpstrokeError) -> Box<Aborted> {
        self.facts
            .abort(reached, Some(self.lock), RootClaim::NotCreated, error)
    }
}

/// P3b — the owner record published, then the private skeleton.
#[derive(Debug)]
pub struct OwnerRecordPublished {
    facts: Facts,
    lock: RunLock,
    owner: OwnerRecord,
}

impl OwnerRecordPublished {
    pub(super) fn new(previous: PrivateDirCreated, owner: OwnerRecord) -> Self {
        Self {
            facts: previous.facts,
            lock: previous.lock,
            owner,
        }
    }

    /// P3c's refusals, which say whether the root is this creator's.
    pub(super) fn abort(
        self,
        reached: Prefix,
        root: RootClaim,
        error: UpstrokeError,
    ) -> Box<Aborted> {
        self.facts.abort(reached, Some(self.lock), root, error)
    }
}

/// P3c — the execution root claimed under the marker that locates the run
/// and the owner record that authenticates it, and the case policy
/// observed at the root.
#[derive(Debug)]
pub struct ExecutionRootCreated {
    facts: Facts,
    lock: RunLock,
    owner: OwnerRecord,
    case_fold: bool,
}

impl ExecutionRootCreated {
    pub(super) fn new(previous: OwnerRecordPublished, case_fold: bool) -> Self {
        Self {
            facts: previous.facts,
            lock: previous.lock,
            owner: previous.owner,
            case_fold,
        }
    }

    pub(super) fn facts(&self) -> &Facts {
        &self.facts
    }

    /// The record this run published, so P4's refusal can name the boundary
    /// it is about to probe under.
    pub(super) fn owner(&self) -> &OwnerRecord {
        &self.owner
    }

    /// The run lock's cleanup scope, entered for the stretch of P4 that
    /// spawns the probes: a Unix reaper takes its cleanup-lease paths from
    /// the thread-local scope at spawn, and a probe's reaper that outlives
    /// this coordinator must hold R28 like any other.
    pub(super) fn cleanup_scope(&self) -> crate::rundir::CleanupScope {
        self.lock.enter_cleanup_scope()
    }

    pub(super) fn abort(self, reached: Prefix, error: UpstrokeError) -> Box<Aborted> {
        self.facts
            .abort(reached, Some(self.lock), RootClaim::Owned, error)
    }
}

/// P4 — the `RunnerPreflight` certified: the shell probe, then one probe per
/// recorded agent.
#[derive(Debug)]
pub struct ProbesCertified {
    facts: Facts,
    lock: RunLock,
    probed: Vec<String>,
    case_fold: bool,
}

impl ProbesCertified {
    pub(super) fn new(previous: ExecutionRootCreated, probed: Vec<String>) -> Self {
        Self {
            facts: previous.facts,
            lock: previous.lock,
            probed,
            case_fold: previous.case_fold,
        }
    }

    pub(super) fn facts(&self) -> &Facts {
        &self.facts
    }

    pub(super) fn abort(self, reached: Prefix, error: UpstrokeError) -> Box<Aborted> {
        self.facts
            .abort(reached, Some(self.lock), RootClaim::Owned, error)
    }
}

/// P5 — the plan written, the log open, no committed first line.
#[derive(Debug)]
pub struct LogOpened {
    facts: Facts,
    lock: RunLock,
    log: EventLog,
    probed: Vec<String>,
    case_fold: bool,
}

impl LogOpened {
    pub(super) fn new(previous: ProbesCertified, log: EventLog) -> Self {
        Self {
            facts: previous.facts,
            lock: previous.lock,
            log,
            probed: previous.probed,
            case_fold: previous.case_fold,
        }
    }

    pub(super) fn facts(&self) -> &Facts {
        &self.facts
    }

    pub(super) fn probed(&self) -> &[String] {
        &self.probed
    }

    /// P3c's observation at the root this run created.
    pub(super) fn case_fold(&self) -> bool {
        self.case_fold
    }

    /// The handle is dropped with the witness: an abort here has not
    /// crossed P5b, and cleanup removes the log with the public half.
    pub(super) fn abort(self, reached: Prefix, error: UpstrokeError) -> Box<Aborted> {
        drop(self.log);
        self.facts
            .abort(reached, Some(self.lock), RootClaim::Owned, error)
    }
}

/// P5b — `committed.json` published. **From here the creator deletes
/// nothing**, so this witness has no `abort`.
#[derive(Debug)]
pub struct CommitRecordPublished {
    facts: Facts,
    lock: RunLock,
    log: EventLog,
    record: CommitRecord,
    line: TopologyLine,
    stamped: RunStarted4,
}

impl CommitRecordPublished {
    pub(super) fn new(
        previous: LogOpened,
        record: CommitRecord,
        line: TopologyLine,
        stamped: RunStarted4,
    ) -> Self {
        Self {
            facts: previous.facts,
            lock: previous.lock,
            log: previous.log,
            record,
            line,
            stamped,
        }
    }

    pub(super) fn facts(&self) -> &Facts {
        &self.facts
    }

    pub(super) fn record(&self) -> &CommitRecord {
        &self.record
    }

    pub(super) fn line(&self) -> &TopologyLine {
        &self.line
    }

    pub(super) fn log_mut(&mut self) -> &mut EventLog {
        &mut self.log
    }

    /// Give the poisoned handle back so the append-error protocol can drop
    /// it and reopen through `Event.OpenLog`.
    pub(super) fn into_parts(self) -> (Facts, RunLock, EventLog, CommitRecord) {
        (self.facts, self.lock, self.log, self.record)
    }
}

/// P6 — `run_started(4)` durable, marker still present.
#[derive(Debug)]
pub struct RunStartedDurable {
    facts: Facts,
    lock: RunLock,
    log: EventLog,
    fold: TopologyFold,
    event: TopologyEvent,
    /// `committed.json`, carried so the loop can name the digest the
    /// creator computed. Dropped at P6 before erratum-E6-adjacent work
    /// showed the loop needs it too.
    commit: CommitRecord,
    record: RunStarted4,
}

impl RunStartedDurable {
    pub(super) fn new(
        previous: CommitRecordPublished,
        fold: TopologyFold,
        event: TopologyEvent,
    ) -> Self {
        let record = previous.stamped.clone();
        let (facts, lock, log, commit) = previous.into_parts();
        Self {
            facts,
            lock,
            commit,
            log,
            fold,
            event,
            record,
        }
    }

    pub(super) fn facts(&self) -> &Facts {
        &self.facts
    }
}

/// P7 — the marker removed.
#[derive(Debug)]
pub struct MarkerRemoved {
    facts: Facts,
    lock: RunLock,
    log: EventLog,
    fold: TopologyFold,
    event: TopologyEvent,
    /// `committed.json`, carried so the loop can name the digest the
    /// creator computed. Dropped at P6 before erratum-E6-adjacent work
    /// showed the loop needs it too.
    commit: CommitRecord,
    record: RunStarted4,
}

impl MarkerRemoved {
    pub(super) fn new(previous: RunStartedDurable) -> Self {
        Self {
            commit: previous.commit,
            facts: previous.facts,
            lock: previous.lock,
            log: previous.log,
            fold: previous.fold,
            event: previous.event,
            record: previous.record,
        }
    }

    pub(super) fn facts(&self) -> &Facts {
        &self.facts
    }

    /// The record P6 committed — the authority for P8's ref and base.
    pub(super) fn record(&self) -> &RunStarted4 {
        &self.record
    }
}

/// P8 — the integration ref created zero-old. **The run exists.**
#[derive(Debug)]
pub struct Started {
    facts: Facts,
    lock: RunLock,
    log: EventLog,
    fold: TopologyFold,
    event: TopologyEvent,
    /// `committed.json`, carried so the loop can name the digest the
    /// creator computed. Dropped at P6 before erratum-E6-adjacent work
    /// showed the loop needs it too.
    commit: CommitRecord,
    record: RunStarted4,
}

impl Started {
    pub(super) fn new(previous: MarkerRemoved) -> Self {
        Self {
            commit: previous.commit,
            facts: previous.facts,
            lock: previous.lock,
            log: previous.log,
            fold: previous.fold,
            event: previous.event,
            record: previous.record,
        }
    }

    /// The run this created.
    #[must_use]
    pub fn run_id(&self) -> &str {
        self.facts.checked().run_id()
    }

    /// Both halves of the run directory.
    #[must_use]
    pub fn paths(&self) -> &RunPaths {
        self.facts.paths()
    }

    /// The `run_started(4)` this run is founded on, with the five fields the
    /// witnesses stamped.
    #[must_use]
    pub fn run_started(&self) -> &RunStarted4 {
        &self.record
    }

    /// The exact event the fold applied — the bytes on disk, read back,
    /// never a second serialization.
    #[must_use]
    pub fn event(&self) -> &TopologyEvent {
        &self.event
    }

    /// The append handle P6 committed through.
    pub fn log(&mut self) -> &mut EventLog {
        &mut self.log
    }

    /// The fold, with `run_started` applied.
    #[must_use]
    pub fn fold(&self) -> &TopologyFold {
        &self.fold
    }

    /// Take the run apart for the loop that will drive it.
    #[must_use]
    /// The run this created, as the loop's own state.
    ///
    /// **`decisions.sequential_substrate.engine` is one sentence about both
    /// paths**: "`TopologyRun` drives schema 4 at max_parallel = 1
    /// synchronously; every path exists here before Tokio." A fresh run is
    /// created by P0-P8 and a resumed one by the recovery order, and both
    /// then reach the same loop. Before this, only the resumed one could:
    /// nothing consumed `Started`, so `pr_sequence[8]`'s scope — which names
    /// "serialized run creation P0-P8" and the dispatch chain in one
    /// sentence — was half unreachable.
    ///
    /// The worktree lock is a parameter because the creator holds it across
    /// the census and the whole run, and it is not this chain's to mint.
    ///
    /// **Infallible, and the signature says so.** An earlier draft returned
    /// a `Result` "for symmetry with the recovery path", and the `# Errors`
    /// section that justified it outlived the `Result` itself — a doc
    /// promising a failure mode the type cannot express.
    pub fn into_handle(
        self,
        worktree: crate::rundir::WorktreeLock,
    ) -> super::super::recover::RunHandle {
        super::super::recover::RunHandle::created(
            self.record,
            self.commit.run_started_sha256,
            self.log,
            self.fold,
            self.lock,
            worktree,
        )
    }

    /// The created run's parts, for the caller that assembles its own
    /// handle rather than taking [`Self::into_handle`]'s.
    ///
    /// **Every element is a resource.** The two locks are guards whose whole
    /// contract is to be held; dropping the tuple drops both and releases a
    /// run's claim on its worktree while the run is still live.
    #[must_use]
    pub fn into_parts(self) -> (RunPaths, RunLock, EventLog, TopologyFold, TopologyEvent) {
        (self.facts.paths, self.lock, self.log, self.fold, self.event)
    }
}
