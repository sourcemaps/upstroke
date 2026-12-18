#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::path::{Path, PathBuf};

use super::*;
use crate::agent::proc::ProcessOutput;
use crate::engine::topology::dispatch::DispatchKind;
use crate::engine::topology::settle::{ManagedWorktrees, RetryRequest};
use crate::runner::CommandSpec;
use crate::topology::effects::{EventSite, Injection, SnapshotSite, WorktreeSite};

pub(super) const APPEND: EffectSiteId = EffectSiteId::Event(EventSite::Append);
pub(super) const STAGE: EffectSiteId = EffectSiteId::Object(ObjectSite::CandidateStage);
pub(super) const WRITE_TREE: EffectSiteId = EffectSiteId::Object(ObjectSite::CandidateWriteTree);
pub(super) const SNAPSHOT_COMMIT: EffectSiteId =
    EffectSiteId::Object(ObjectSite::SnapshotCommitTree);
pub(super) const SNAPSHOT_INTENT: EffectSiteId = EffectSiteId::Snapshot(SnapshotSite::WriteIntent);
pub(super) const SNAPSHOT_ADD: EffectSiteId = EffectSiteId::Snapshot(SnapshotSite::Add);
pub(super) const SNAPSHOT_REMOVE: EffectSiteId = EffectSiteId::Snapshot(SnapshotSite::Remove);
pub(super) const VERIFY: EffectSiteId = EffectSiteId::Worktree(WorktreeSite::Verify);
pub(super) const SCRUB: EffectSiteId = EffectSiteId::Worktree(WorktreeSite::Remove);

pub(super) const GENERATION: GenerationId = GenerationId(0);

const WORKED: &[u8] = b"the agent edited this, and the capture stages it\n";
pub(super) const WORKED_PATH: &str = "worked.txt";

pub(super) fn agent_edits(worktree: &Path) {
    write_file(&worktree.join(WORKED_PATH), WORKED);
}

pub(super) struct Process {
    pub(super) ledger: InvocationLedger,
}

impl Process {
    pub(super) fn new() -> Self {
        Self {
            ledger: InvocationLedger::new(),
        }
    }

    pub(super) fn balances(&self) -> bool {
        self.ledger.balances()
    }
}

pub(super) fn index_blobs(worktree: &Path) -> Vec<String> {
    git(worktree, &["ls-files", "-s"])
        .lines()
        .filter_map(|line| line.split_whitespace().nth(1).map(str::to_owned))
        .collect()
}

pub(super) fn unreachable_ephemeral_commits(base: &Path) -> Vec<String> {
    unreachable_objects(base)
        .expect("fsck")
        .into_iter()
        .filter(|id| {
            git(base, &["cat-file", "-t", id]) == "commit"
                && git(base, &["log", "-1", "--format=%s", id])
                    == "upstroke: ephemeral snapshot input"
        })
        .collect()
}

pub(super) struct CostedReview {
    pub(super) cost_usd: f64,
}

impl ReviewPasses for CostedReview {
    fn run(
        &self,
        _cx: &review::ReviewCx<'_>,
        _runner: &dyn Runner,
        _invocations: &review::ReviewInvocations,
    ) -> Result<review::ReviewOutcome, UpstrokeError> {
        Ok(review::ReviewOutcome {
            result: review::ReviewResult::Judged(crate::ir::Verdict {
                pass: true,
                reasons: Vec::new(),
                required_changes: Vec::new(),
                needs_human: false,
            }),
            cost_usd: Some(self.cost_usd),
            invocations: 1,
            transcript: PathBuf::new(),
            never_started: false,
        })
    }
}

#[derive(Default)]
pub(super) struct SpendingAccount {
    pub(super) spend: crate::engine::topology::select::Spend,
    pub(super) charged: Vec<ReviewRecord>,
}

impl ReviewAccount for SpendingAccount {
    fn charge(&mut self, review: &ReviewRecord) {
        self.spend.record_review_cost(ALPHA, review.cost_usd);
        self.charged.push(review.clone());
    }
}

pub(super) struct ContendingReview<'r> {
    pub(super) recording: &'r crate::engine::topology::scaffold::RecordingRunner,
    pub(super) refusal: std::sync::Mutex<Option<String>>,
}

impl ReviewPasses for ContendingReview<'_> {
    fn run(
        &self,
        cx: &review::ReviewCx<'_>,
        runner: &dyn Runner,
        invocations: &review::ReviewInvocations,
    ) -> Result<review::ReviewOutcome, UpstrokeError> {
        let request = |invocation: &InvocationId| {
            crate::runner::review_request(
                CommandSpec::new(cx.adapter.id()).arg("--review"),
                cx.workspace.to_path_buf(),
                AgentId::new(cx.adapter.id()),
                cx.timeout,
                invocation.clone(),
            )
        };
        let (pass, reask) = (request(&invocations.pass), request(&invocations.reask));
        self.recording.hold();
        std::thread::scope(|scope| {
            let running = scope.spawn(|| runner.run_blocking(&pass));
            assert_eq!(
                self.recording
                    .await_waiting(1, std::time::Duration::from_secs(60)),
                vec![invocations.pass.clone()],
                "the pass's process is in flight, held by the double"
            );
            self.recording.stop_holding();
            let refused = runner
                .run_blocking(&reask)
                .expect_err("a second process of the reviewer's agent cannot take its slot");
            *self
                .refusal
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(refused.to_string());
            self.recording
                .complete(
                    &invocations.pass,
                    Ok(ProcessOutput {
                        code: Some(0),
                        stdout: String::new(),
                        stderr: String::new(),
                        duration: std::time::Duration::from_millis(1),
                        timed_out: false,
                        output_limited: false,
                    }),
                )
                .expect("the held pass completes");
            running
                .join()
                .expect("the pass's thread")
                .expect("the pass's process ended");
        });
        Ok(review::ReviewOutcome {
            result: review::ReviewResult::Judged(crate::ir::Verdict {
                pass: true,
                reasons: Vec::new(),
                required_changes: Vec::new(),
                needs_human: false,
            }),
            cost_usd: None,
            invocations: 1,
            transcript: PathBuf::new(),
            never_started: false,
        })
    }
}

pub(super) fn retained_tree(worktree: &Path) -> String {
    agent_edits(worktree);
    git(worktree, &["add", "-A"]);
    git(worktree, &["write-tree"])
}

pub(super) fn settle_retry(
    run: &mut Run,
    reservations: &mut Reservations,
    dispatched: &Dispatched,
    retained: &str,
) -> RetryOutcome {
    let plan = run.attempt_plan(ALPHA, 2);
    let request = RetryRequest {
        key: ALPHA,
        slot: dispatched.slot.clone(),
        retained_tree: retained.to_owned(),
        binding: plan.binding.clone(),
        rung: plan.rung,
        pool: plan.pool.clone(),
        materialization: None,
    };
    settle::retry(
        run.emitter.fold(),
        reservations,
        &ManagedWorktrees::new(&run.fixture.manager),
        run.hooks.effects(),
        &request,
    )
    .expect("a worktree that does not verify is a decision, not an error")
}

pub(super) fn authorized_plan(run: &Run, authorized: &AttemptStarted4) -> AttemptPlan {
    AttemptPlan {
        attempt: authorized.attempt,
        rung: authorized.rung,
        binding: authorized.binding.clone(),
        pool: authorized.pool.clone(),
        resume_session: authorized.resume_session.clone(),
        materialization_observed: authorized.materialization_observed,
        ..run.attempt_plan(ALPHA, authorized.attempt.0)
    }
}

pub(super) fn git_dir(worktree: &Path) -> PathBuf {
    PathBuf::from(git(worktree, &["rev-parse", "--absolute-git-dir"]))
}

pub(super) fn adopted_generation(run: &Run) -> Dispatched {
    Dispatched {
        key: ALPHA,
        generation: GENERATION,
        base: run.base(),
        slot: crate::engine::topology::dispatch::task_slot(ALPHA, GENERATION),
        worktree: run
            .fixture
            .manager
            .slot_path(&crate::engine::topology::dispatch::task_slot(
                ALPHA, GENERATION,
            )),
        kind: DispatchKind::Ordinary {
            paths: run.predicted(ALPHA),
        },
        materialized: None,
    }
}

pub(super) const CHILD: &str = "engine::topology::attempt::tests::attempt_kill_child";

/// Whether Git lists `worktree` among the repository's registered worktrees:
/// a settlement that removes the directory by hand, or only the intent, leaves
/// the registration, and `git worktree add` refuses the path until it is pruned.
pub(super) fn registered_with_git(run: &Run, worktree: &Path) -> bool {
    run.fixture
        .manager
        .worktree_records()
        .expect("worktree records")
        .iter()
        .any(|record| listed_as(record.path(), worktree))
}

/// Whether a registration's path names `worktree`, compared by name and by the
/// parent directory, which outlives the worktree: `util::same_path` resolves
/// both paths and cannot compare a removed worktree with a stale registration
/// of it.
fn listed_as(listed: &Path, worktree: &Path) -> bool {
    listed.file_name() == worktree.file_name()
        && match (listed.parent(), worktree.parent()) {
            (Some(listed), Some(wanted)) => crate::util::same_path(listed, wanted),
            _ => false,
        }
}

pub(super) struct HealsTheStoreAtAWait<'h> {
    inner: &'h mut dyn TopologyHooks,
    ledger: crate::util::DurabilityLedger,
    cause: Option<String>,
    admin: PathBuf,
    waits: usize,
    pub(super) healed_at: Option<usize>,
}

impl<'h> HealsTheStoreAtAWait<'h> {
    pub(super) fn over(inner: &'h mut dyn TopologyHooks, admin: PathBuf) -> Self {
        let ledger = inner.effects().durability_ledger();
        Self {
            inner,
            ledger,
            cause: None,
            admin,
            waits: 0,
            healed_at: None,
        }
    }
}

impl crate::workspace_manager::EffectHooks for HealsTheStoreAtAWait<'_> {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        let effects = self.inner.effects();
        let answer = effects.phase(site, phase);
        self.cause = effects.refusal_cause();
        answer
    }

    fn refusal_cause(&self) -> Option<String> {
        self.cause.clone()
    }

    fn durability_ledger(&self) -> crate::util::DurabilityLedger {
        self.ledger.clone()
    }

    fn registry_pause(&mut self, _pause: std::time::Duration) -> Result<(), UpstrokeError> {
        self.waits += 1;
        if self.healed_at.is_none() && self.admin.exists() {
            remove_dir(&self.admin.join("gitdir"));
            remove_file(&self.admin.join("commondir"));
            remove_dir(&self.admin);
            self.healed_at = Some(self.waits);
        }
        Ok(())
    }
}

impl TopologyHooks for HealsTheStoreAtAWait<'_> {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        self
    }

    fn rundir(&mut self) -> &mut dyn crate::rundir::RunDirHooks {
        self.inner.rundir()
    }

    fn events(&mut self) -> &mut dyn crate::events::log::EventHooks {
        self.inner.events()
    }

    fn container(&mut self) -> &mut dyn crate::runner::container::ContainerHooks {
        self.inner.container()
    }

    fn spawn(&mut self) -> &mut dyn crate::agent::proc::SpawnHooks {
        self.inner.spawn()
    }

    fn folded(
        &mut self,
        fold: &crate::topology::fold::TopologyFold,
        events: &[crate::topology::events::TopologyEvent],
    ) {
        self.inner.folded(fold, events);
    }
}

pub(super) fn repair_at(run: &mut Run, base: &str) -> (Dispatched, AttemptPlan) {
    let side = run.fixture.side.clone();
    repair_from(run, base, &side)
}

/// A repair dispatched at `base`, materialized from `source_commit` as its
/// protected candidate.
pub(super) fn repair_from(
    run: &mut Run,
    base: &str,
    source_commit: &str,
) -> (Dispatched, AttemptPlan) {
    use crate::engine::topology::dispatch::{DispatchRequest, dispatch};

    let source = run.protect_candidate(source_commit);
    let repair = run.spawn_repair(ALPHA);
    let request = DispatchRequest {
        key: repair,
        generation: GENERATION,
        base: crate::topology::events::CommitSha(base.to_owned()),
        kind: DispatchKind::Repair {
            root: ALPHA,
            source,
        },
    };
    let dispatched = dispatch(
        &run.fixture.manager,
        &mut run.hooks,
        &mut run.emitter,
        &request,
    )
    .expect("the repair dispatches");
    let mut plan = run.attempt_plan(repair, 1);
    plan.materialization_observed = dispatched.materialized;
    (dispatched, plan)
}

pub(super) fn tree_of(run: &Run, commit: &str) -> String {
    git(
        &run.fixture.base,
        &["rev-parse", &format!("{commit}^{{tree}}")],
    )
}

/// The worker's whole conflict-resolution vocabulary: a file write. It
/// resolves a conflicted file with its file tools and writes the resolution
/// manifest with the same tools; it runs no git command, because an edit
/// profile has none to run (DESIGN §16, §20) and the engine owns git (§4).
pub(super) fn declare(worktree: &Path, manifest: &str) {
    write_file(
        &worktree.join(crate::workspace_manager::RESOLUTION_MANIFEST),
        manifest.as_bytes(),
    );
}

pub(super) fn tree_names(worktree: &Path, tree: &str) -> Vec<String> {
    git(worktree, &["ls-tree", "-r", "--name-only", tree])
        .lines()
        .map(str::to_owned)
        .collect()
}

pub(super) fn unmerged_paths(worktree: &Path) -> Vec<String> {
    let mut paths: Vec<String> = git(worktree, &["diff-files", "--name-only", "--diff-filter=U"])
        .lines()
        .map(str::to_owned)
        .collect();
    paths.sort();
    paths.dedup();
    paths
}

/// The four conflict shapes the design names at once — default markers,
/// `conflict-marker-size=8`, a `-merge` binary, and a delete/modify — in one
/// worktree: the base changes four files the ancestor had, and the one
/// candidate commit changes three of them differently and deletes the fourth.
fn four_shapes(run: &mut Run) -> (String, String) {
    let head = run.fixture.head.clone();
    let attributes = run.commit_with(
        &head,
        ".gitattributes",
        "c.bin -merge\nm8.txt conflict-marker-size=8\n",
        "four-attrs",
    );
    let mut ancestor = attributes;
    for (file, content) in [
        ("c.txt", "shared\n"),
        ("m8.txt", "shared\n"),
        ("c.bin", "\u{0}\u{1}shared\n"),
        ("d.txt", "shared\n"),
    ] {
        ancestor = run.commit_with(&ancestor, file, content, &format!("four-ancestor-{file}"));
    }
    let mut base = ancestor.clone();
    for (file, content) in [
        ("c.txt", "published\n"),
        ("m8.txt", "published\n"),
        ("c.bin", "\u{0}\u{1}published\n"),
        ("d.txt", "published\n"),
    ] {
        base = run.commit_with(&base, file, content, &format!("four-base-{file}"));
    }
    let source = run.commit_changing(
        &ancestor,
        &[
            ("c.txt", Some("candidate\n")),
            ("m8.txt", Some("candidate\n")),
            ("c.bin", Some("\u{0}\u{1}candidate\n")),
            ("d.txt", None),
        ],
        "four-source",
    );
    (base, source)
}

pub(super) const FOUR_PATHS: [&str; 4] = ["c.bin", "c.txt", "d.txt", "m8.txt"];

pub(super) fn four_shape_conflict(run: &mut Run) -> (Dispatched, AttemptPlan) {
    use crate::topology::events::Materialization;

    let (base, source) = four_shapes(run);
    let (dispatched, plan) = repair_from(run, &base, &source);
    assert_eq!(dispatched.materialized, Some(Materialization::Conflict));
    assert_eq!(
        unmerged_paths(&dispatched.worktree),
        FOUR_PATHS.map(str::to_owned).to_vec(),
        "all four shapes conflicted"
    );
    let m8 = std::fs::read_to_string(dispatched.worktree.join("m8.txt")).expect("m8.txt");
    assert!(
        m8.lines().any(|line| line.starts_with("<<<<<<<< ")),
        "m8.txt carries eight-character markers:\n{m8}"
    );
    assert_eq!(
        std::fs::read(dispatched.worktree.join("c.bin")).expect("c.bin"),
        b"\0\x01published\n",
        "the binary is left as the published side, with no marker"
    );
    assert_eq!(
        std::fs::read_to_string(dispatched.worktree.join("d.txt")).expect("d.txt"),
        "published\n",
        "modify/delete leaves the modified side in the working tree"
    );
    (dispatched, plan)
}

/// A retained retry of a repair generation, reserved, verified against
/// `retained` and started as attempt `attempt`, the way `run::retry_ready`
/// does it; the reservation is returned so the caller can keep it alive.
pub(super) fn retry_in_place(
    run: &mut Run,
    process: &mut Process,
    dispatched: &Dispatched,
    retained: &str,
    attempt: u32,
) -> Reservations {
    use crate::topology::events::Materialization;

    run.retain(dispatched.key, GENERATION, attempt - 1);
    let mut reservations = Reservations::new();
    let mut plan = run.attempt_plan(dispatched.key, attempt);
    let outcome = settle::retry(
        run.emitter.fold(),
        &mut reservations,
        &ManagedWorktrees::new(&run.fixture.manager),
        run.hooks.effects(),
        &RetryRequest {
            key: dispatched.key,
            slot: dispatched.slot.clone(),
            retained_tree: retained.to_owned(),
            binding: plan.binding.clone(),
            rung: plan.rung,
            pool: plan.pool.clone(),
            materialization: Some(Materialization::Retained),
        },
    )
    .expect("the retry decision reads");
    let RetryOutcome::Start(authorized) = outcome else {
        panic!("a retained repair generation retries in place");
    };
    plan.attempt = authorized.attempt;
    plan.resume_session = authorized.resume_session.clone();
    plan.materialization_observed = authorized.materialization_observed;
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the retained retry starts");
    reservations
        .convert(dispatched.key, ReservationKind::Retry)
        .expect("the retry's reservation converts");
    reservations
}

/// The bytes of `path` in `tree`.
pub(super) fn blob_in(worktree: &Path, tree: &str, path: &str) -> Vec<u8> {
    crate::workspace_manager::fixture::git_out(
        worktree,
        &["cat-file", "-p", &format!("{tree}:{path}")],
    )
    .stdout
}

pub(super) struct ActAtPhase<'a> {
    pub(super) inner: &'a mut crate::engine::topology::scaffold::Hooks,
    pub(super) at: (EffectSiteId, HookPhase),
    pub(super) act: Option<Box<dyn FnOnce()>>,
}

impl crate::workspace_manager::EffectHooks for ActAtPhase<'_> {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        if (site, phase) == self.at {
            if let Some(act) = self.act.take() {
                act();
            }
        }
        crate::engine::topology::seams::TopologyHooks::effects(&mut *self.inner).phase(site, phase)
    }

    fn refusal_cause(&self) -> Option<String> {
        None
    }
}

impl crate::engine::topology::seams::TopologyHooks for ActAtPhase<'_> {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        self
    }

    fn rundir(&mut self) -> &mut dyn crate::rundir::RunDirHooks {
        self.inner.rundir()
    }

    fn events(&mut self) -> &mut dyn crate::events::log::EventHooks {
        self.inner.events()
    }

    fn container(&mut self) -> &mut dyn crate::runner::container::ContainerHooks {
        self.inner.container()
    }

    fn spawn(&mut self) -> &mut dyn crate::agent::proc::SpawnHooks {
        self.inner.spawn()
    }
}
