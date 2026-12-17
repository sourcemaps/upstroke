use std::path::{Path, PathBuf};

use super::*;
use crate::agent::proc::ProcessOutput;
use crate::engine::topology::dispatch::DispatchKind;
use crate::engine::topology::identity::{
    ReservationKind, Reservations, SequenceIdentities, SlotPair, is_slotted,
};
use crate::engine::topology::scaffold::{
    AGENT, ALPHA, RETAINED_SESSION, Run, kill_child_and_adopt,
    kill_child_and_adopt_in_a_scratch_tree, kill_child_environment, kill_dir,
};
use crate::engine::topology::settle::{self, ManagedWorktrees, RetryOutcome, RetryRequest};
use crate::runner::{AgentId, CommandSpec};
use crate::topology::effects::{
    EffectSiteId, EventSite, HookPhase, Injection, InjectionMode, ObjectResidue, ObjectSite,
    ResidueElement, SnapshotSite, SubEffectPoint, WorktreeSite,
};
use crate::topology::events::{GenerationCloseReason, GenerationId, SessionId};
use crate::topology::fold::{GenerationClass, TaskState};
use crate::workspace_manager::fixture::Fixture;
use crate::workspace_manager::fixture::{
    KillableGitChild, died_by_kill, fan_out_directory, git, remove_dir, remove_file, time_git,
    write_file,
};
use crate::workspace_manager::{
    NoHooks, ResidueTarget, SnapshotInput, SnapshotName, VerifyFailure, classify_object_residue,
    object_directory, observed_residue_elements, temporary_object_files, unreachable_objects,
};

const APPEND: EffectSiteId = EffectSiteId::Event(EventSite::Append);
const STAGE: EffectSiteId = EffectSiteId::Object(ObjectSite::CandidateStage);
const WRITE_TREE: EffectSiteId = EffectSiteId::Object(ObjectSite::CandidateWriteTree);
const SNAPSHOT_COMMIT: EffectSiteId = EffectSiteId::Object(ObjectSite::SnapshotCommitTree);
const SNAPSHOT_INTENT: EffectSiteId = EffectSiteId::Snapshot(SnapshotSite::WriteIntent);
const SNAPSHOT_ADD: EffectSiteId = EffectSiteId::Snapshot(SnapshotSite::Add);
const SNAPSHOT_REMOVE: EffectSiteId = EffectSiteId::Snapshot(SnapshotSite::Remove);
const VERIFY: EffectSiteId = EffectSiteId::Worktree(WorktreeSite::Verify);
const SCRUB: EffectSiteId = EffectSiteId::Worktree(WorktreeSite::Remove);

const GENERATION: GenerationId = GenerationId(0);

const WORKED: &[u8] = b"the agent edited this, and the capture stages it\n";
const WORKED_PATH: &str = "worked.txt";

fn agent_edits(worktree: &Path) {
    write_file(&worktree.join(WORKED_PATH), WORKED);
}

struct Process {
    ledger: InvocationLedger,
}

impl Process {
    fn new() -> Self {
        Self {
            ledger: InvocationLedger::new(),
        }
    }

    fn balances(&self) -> bool {
        self.ledger.balances()
    }
}

macro_rules! context {
    ($run:expr, $process:expr) => {
        AttemptContext {
            manager: &$run.fixture.manager,
            hooks: &mut $run.hooks,
            emitter: &mut $run.emitter,
            runner: &$run.runner,
            ledger: &mut $process.ledger,
            adapters: &crate::engine::topology::scaffold::ScaffoldAdapters::new(),
            paths: &$run.paths,
            reviews: &crate::engine::attempt::LegacyReviewPasses,
            input_policy: &crate::engine::attempt::LegacyReviewInputPolicy,
        }
    };
}

fn index_blobs(worktree: &Path) -> Vec<String> {
    git(worktree, &["ls-files", "-s"])
        .lines()
        .filter_map(|line| line.split_whitespace().nth(1).map(str::to_owned))
        .collect()
}

fn unreachable_ephemeral_commits(base: &Path) -> Vec<String> {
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

struct CostedReview {
    cost_usd: f64,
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
struct SpendingAccount {
    spend: crate::engine::topology::select::Spend,
    charged: Vec<ReviewRecord>,
}

impl ReviewAccount for SpendingAccount {
    fn charge(&mut self, review: &ReviewRecord) {
        self.spend.record_review_cost(ALPHA, review.cost_usd);
        self.charged.push(review.clone());
    }
}

struct ContendingReview<'r> {
    recording: &'r crate::engine::topology::scaffold::RecordingRunner,
    refusal: std::sync::Mutex<Option<String>>,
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

fn retained_tree(worktree: &Path) -> String {
    agent_edits(worktree);
    git(worktree, &["add", "-A"]);
    git(worktree, &["write-tree"])
}

fn settle_retry(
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

fn authorized_plan(run: &Run, authorized: &AttemptStarted4) -> AttemptPlan {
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

fn git_dir(worktree: &Path) -> PathBuf {
    PathBuf::from(git(worktree, &["rev-parse", "--absolute-git-dir"]))
}

#[test]
#[ignore = "spawned as a subprocess by the T-ATTEMPT kill tests"]
fn attempt_kill_child() {
    let (dir, which) = kill_child_environment();
    let mut run = Run::started("killattempt");
    run.hand_off(&dir);
    let dispatched = run.dispatch(ALPHA, 0);
    let plan = run.attempt_plan(ALPHA, 1);
    let mut process = Process::new();
    let started = context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("start");

    if which == "in_attempt" {
        run.arm(STAGE, HookPhase::Before, Injection::Kill);
        let _ = context!(run, process).capture(dispatched.site());
        panic!("`in_attempt`: the capture returned past the kill armed before the stage");
    }

    if which == "retry" {
        let tree = retained_tree(&dispatched.worktree);
        run.retain(ALPHA, GENERATION, 1);
        let mut reservations = Reservations::new();
        let RetryOutcome::Start(authorized) =
            settle_retry(&mut run, &mut reservations, &dispatched, &tree)
        else {
            panic!("the retained worktree of this prefix verifies");
        };
        let retry = authorized_plan(&run, &authorized);
        run.arm(STAGE, HookPhase::Before, Injection::Kill);
        context!(run, process)
            .start(dispatched.site(), &retry)
            .expect("the retry starts");
        reservations
            .convert(ALPHA, ReservationKind::Retry)
            .expect("converted at `attempt_started(retry)`");
        let _ = context!(run, process).capture(dispatched.site());
        panic!("`retry`: the retry's capture returned past the kill armed before the stage");
    }

    agent_edits(&dispatched.worktree);
    if which == "after_capture" {
        run.arm(WRITE_TREE, HookPhase::After, Injection::Kill);
        let _ = context!(run, process).capture(dispatched.site());
        panic!("`after_capture`: the capture returned past the kill armed after the write-tree");
    }
    if which == "after_stage" {
        run.arm(STAGE, HookPhase::After, Injection::Kill);
        let _ = context!(run, process).capture(dispatched.site());
        panic!("`after_stage`: the capture returned past the kill armed after the stage");
    }
    if which == "before_write_tree" {
        run.arm(WRITE_TREE, HookPhase::Before, Injection::Kill);
        let _ = context!(run, process).capture(dispatched.site());
        panic!(
            "`before_write_tree`: the capture returned past the kill armed before the write-tree"
        );
    }

    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("capture");
    match which.as_str() {
        "after_snapshot_commit" => run.arm(SNAPSHOT_COMMIT, HookPhase::After, Injection::Kill),
        "id_unread" => run.arm_point(
            SNAPSHOT_COMMIT,
            SubEffectPoint::IdUnread,
            InjectionMode::Kill,
        ),
        "after_snapshot_intent" => run.arm(SNAPSHOT_INTENT, HookPhase::After, Injection::Kill),
        "before_snapshot_add" => run.arm(SNAPSHOT_ADD, HookPhase::Before, Injection::Kill),
        "after_snapshot_add" => run.arm(SNAPSHOT_ADD, HookPhase::After, Injection::Kill),
        other => panic!("unknown site `{other}`"),
    }
    let review_inputs = run.review_inputs();
    let assessed = context!(run, process)
        .assess(
            dispatched.site(),
            &plan,
            &started,
            &capture,
            &review_inputs.diff,
            crate::ir::TaskKind::Implement,
        )
        .expect("the scaffold's adapter parses its own worker output");
    let _ = context!(run, process).judge(
        dispatched.site(),
        &plan,
        Judging {
            run: &started,
            capture: &capture,
            assessed: &assessed,
        },
        &review_inputs,
        &|pass| crate::review::ReviewInvocations {
            pass: started.identities.review_pass(pass, 0),
            reask: started.identities.review_reask(pass, 0),
        },
    );
    panic!("`{which}`: the assessment and judgement returned past the kill armed for the snapshot");
}

fn adopted_generation(run: &Run) -> Dispatched {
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

const CHILD: &str = "engine::topology::attempt::tests::attempt_kill_child";

/// Whether Git lists `worktree` among the repository's registered worktrees:
/// a settlement that removes the directory by hand, or only the intent, leaves
/// the registration, and `git worktree add` refuses the path until it is pruned.
fn registered_with_git(run: &Run, worktree: &Path) -> bool {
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

#[test]
fn kill_after_the_snapshot_intent_before_its_worktree_is_reclaimed_by_the_settlement() {
    for site in ["after_snapshot_intent", "before_snapshot_add"] {
        let (_handoff, mut run) = kill_child_and_adopt_in_a_scratch_tree(CHILD, site);
        let dispatched = adopted_generation(&run);
        let mut process = Process::new();

        let snapshots: Vec<crate::workspace_manager::Slot> = run
            .fixture
            .manager
            .intents()
            .expect("intents")
            .into_iter()
            .filter(|slot| matches!(slot, crate::workspace_manager::Slot::Snapshot { .. }))
            .collect();
        assert_eq!(
            snapshots.len(),
            1,
            "{site}: the synced snapshot intent survives: {snapshots:?}"
        );
        let path = run.fixture.manager.slot_path(&snapshots[0]);
        assert!(
            !path.exists(),
            "{site}: and no snapshot worktree was added for it"
        );
        assert!(
            !run.fixture
                .manager
                .worktree_records()
                .expect("worktree records")
                .iter()
                .any(|record| record
                    .path()
                    .starts_with(run.fixture.manager.execution_root().join("snapshots"))),
            "{site}: nor registered"
        );
        let orphans = unreachable_ephemeral_commits(&run.fixture.base);
        assert_eq!(
            orphans.len(),
            1,
            "{site}: the ephemeral commit written before the intent is unreferenced: {orphans:?}"
        );
        assert!(
            dispatched.worktree.is_dir() && registered_with_git(&run, &dispatched.worktree),
            "{site}: the task worktree stands, registered with Git"
        );

        context!(run, process)
            .settle_interrupted(
                &dispatched,
                crate::topology::events::AttemptNumber(1),
                AttemptOutcome::Interrupted,
            )
            .expect("settle");

        assert!(
            run.fixture.manager.intents().expect("intents").is_empty(),
            "{site}: the snapshot intent naming no worktree was reclaimed, with the task's"
        );
        assert!(
            !dispatched.worktree.exists() && !registered_with_git(&run, &dispatched.worktree),
            "{site}: the task worktree is scrubbed with force and its Git registration is gone"
        );
        assert_eq!(
            unreachable_ephemeral_commits(&run.fixture.base),
            orphans,
            "{site}: the ephemeral commit is left to Git"
        );
        assert_eq!(
            run.emitter.durable_kinds().last().copied(),
            Some("attempt_interrupted"),
            "{site}: the settlement appends the interruption"
        );
        assert_eq!(run.task_state(ALPHA), TaskState::Pending, "{site}");
        run.replay_twice_equal();
    }
}

#[test]
fn halt_cancels_in_flight_attempt() {
    let mut run = Run::started("halt");
    let dispatched = run.dispatch(ALPHA, 0);
    let plan = run.attempt_plan(ALPHA, 1);
    let mut process = Process::new();

    let started = context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("start");

    let reviewer = started.identities.review_pass(0, 0);
    process
        .ledger
        .register_slotted(
            &reviewer,
            SlotPair {
                agent: "claude-code".to_owned(),
                pool: Some("scaffold-pool".to_owned()),
            },
            &Standing::of(run.emitter.fold(), &reviewer),
        )
        .expect("the pair its role takes");
    assert!(!process.balances(), "the run is genuinely in flight");
    assert_eq!(process.ledger.running(), vec![reviewer.render()]);
    assert!(process.ledger.slots().holds(&reviewer));

    let cancelled = context!(run, process)
        .cancel_in_flight(&dispatched, crate::topology::events::AttemptNumber(1))
        .expect("halt");

    assert_eq!(cancelled, 1, "the in-flight invocation was cancelled");
    assert!(
        process.balances(),
        "and the ledger balances, its slot table included: slots={:?} running={:?}",
        process.ledger.slots().is_empty(),
        process.ledger.running()
    );

    let events = run.emitter.durable_events();
    let crate::topology::events::TopologyEventBody::AttemptInterrupted { data } =
        &events.last().expect("a terminal").body
    else {
        panic!("a halt appends the same terminal an interruption does");
    };
    assert!(data.detail.contains("halted"), "{}", data.detail);
    assert_eq!(
        run.emitter.generation_class(ALPHA, GENERATION),
        GenerationClass::Closed
    );
    assert_eq!(run.task_state(ALPHA), TaskState::Pending);
    assert!(
        !dispatched.worktree.exists(),
        "and the residue is discarded, the same way an interruption discards it"
    );
}

struct HealsTheStoreAtAWait<'h> {
    inner: &'h mut dyn TopologyHooks,
    ledger: crate::util::DurabilityLedger,
    cause: Option<String>,
    admin: PathBuf,
    waits: usize,
    healed_at: Option<usize>,
}

impl<'h> HealsTheStoreAtAWait<'h> {
    fn over(inner: &'h mut dyn TopologyHooks, admin: PathBuf) -> Self {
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

fn stage_elements() -> Vec<ResidueElement> {
    STAGE.residue_elements().to_vec()
}

fn unstaged_work(worktree: &Path) {
    write_file(
        &worktree.join("staging.txt"),
        b"work the interrupted `git add` never finished staging\n",
    );
}

fn plant_stage_residue(base: &Path, worktree: &Path, element: ResidueElement) {
    match element {
        ResidueElement::UnreferencedObject => {
            write_file(
                &worktree.join("orphan.txt"),
                b"an object nothing references\n",
            );
            let id = git(worktree, &["hash-object", "-w", "orphan.txt"]);
            assert!(
                unreachable_objects(base).expect("fsck").contains(&id),
                "the planted blob must really be unreachable"
            );
        }
        ResidueElement::TemporaryObjectFile => {
            // In a fan-out directory the store already holds, where the
            // interrupted `git add`'s own loose write leaves it. Planted at
            // the object root this exercised only the arm the scan always
            // had (`PR258-GRID-PLANTS-AT-THE-OBJECT-ROOT`).
            let objects = object_directory(worktree).expect("the object directory");
            write_file(
                &fan_out_directory(&objects).join("tmp_obj_synthetic"),
                b"half an object\n",
            );
            assert!(temporary_object_files(worktree).expect("temp files"));
        }
        ResidueElement::IndexLock => {
            let dir = PathBuf::from(git(worktree, &["rev-parse", "--absolute-git-dir"]));
            write_file(&dir.join("index.lock"), b"");
        }
        other => panic!("`{other:?}` is not registered for Object.CandidateStage"),
    }
}

#[test]
fn synthetic_git_add_residue_unreferenced_objects_and_index_lock_then_forced_scrub_converges() {
    let elements = stage_elements();
    assert_eq!(
        elements.len(),
        3,
        "Object.CandidateStage registers three elements and this test constructs each: \
         {elements:?}"
    );

    for element in &elements {
        let fixture = Fixture::created("synthetic-stage");
        let manager = &fixture.manager;
        let slot = crate::workspace_manager::Slot::Task {
            key: "synth".to_owned(),
            generation: 0,
        };
        manager.write_intent(&mut NoHooks, &slot).expect("intent");
        let worktree = manager
            .add_worktree(&mut NoHooks, &slot, &fixture.head)
            .expect("worktree");

        let target = ResidueTarget::new(&fixture.base).at(&worktree);
        assert_eq!(
            classify_object_residue(STAGE, &target).expect("classify"),
            ObjectResidue::After,
            "{element:?}: a worktree whose index reflects its tree is the *finished* state"
        );
        unstaged_work(&worktree);
        assert_eq!(
            classify_object_residue(STAGE, &target).expect("classify"),
            ObjectResidue::None,
            "{element:?}: the after-phase reference is now absent and no element is present \
             yet, which is neither class"
        );

        plant_stage_residue(&fixture.base, &worktree, *element);
        assert_eq!(
            observed_residue_elements(STAGE, &target).expect("observe"),
            vec![*element],
            "{element:?}: exactly this element is present, so the classification below is \
             about it and not about a neighbour"
        );
        assert_eq!(
            classify_object_residue(STAGE, &target).expect("classify"),
            ObjectResidue::Internal,
            "{element:?}: the objects-written-reference-unpublished prefix is `Internal`"
        );

        manager
            .remove_worktree(&mut NoHooks, &slot)
            .expect("forced removal converges");
        manager
            .remove_intent(&mut NoHooks, &slot)
            .expect("intent removal converges");
        assert!(!worktree.exists(), "{element:?}: the worktree is gone");
        assert!(
            !manager
                .worktree_records()
                .expect("records")
                .iter()
                .any(|record| crate::util::same_path(record.path(), &worktree)),
            "{element:?}: and it is no longer registered"
        );
        assert!(
            !manager.intent_path(&slot).exists(),
            "{element:?}: and its durable intent left with it"
        );
        manager
            .remove_worktree(&mut NoHooks, &slot)
            .expect("a second removal converges");
        manager
            .remove_intent(&mut NoHooks, &slot)
            .expect("a second intent removal converges");
    }

    let fixture = Fixture::created("synthetic-stage-all");
    let manager = &fixture.manager;
    let slot = crate::workspace_manager::Slot::Task {
        key: "synth".to_owned(),
        generation: 0,
    };
    manager.write_intent(&mut NoHooks, &slot).expect("intent");
    let worktree = manager
        .add_worktree(&mut NoHooks, &slot, &fixture.head)
        .expect("worktree");
    unstaged_work(&worktree);
    for element in &elements {
        plant_stage_residue(&fixture.base, &worktree, *element);
    }
    let target = ResidueTarget::new(&fixture.base).at(&worktree);
    let mut observed = observed_residue_elements(STAGE, &target).expect("observe");
    observed.sort();
    let mut expected = elements.clone();
    expected.sort();
    assert_eq!(observed, expected, "every registered element is present");
    assert_eq!(
        classify_object_residue(STAGE, &target).expect("classify"),
        ObjectResidue::Internal
    );

    let orphan = git(&worktree, &["hash-object", "orphan.txt"]);
    manager
        .remove_worktree(&mut NoHooks, &slot)
        .expect("forced removal converges");
    manager
        .remove_intent(&mut NoHooks, &slot)
        .expect("intent removal converges");
    assert!(!worktree.exists());
    assert!(
        unreachable_objects(&fixture.base)
            .expect("fsck")
            .contains(&orphan),
        "the orphan blob is R27 and is Git's to prune, not the engine's"
    );
    assert!(
        temporary_object_files(&fixture.base).expect("temp files"),
        "and so is the temporary object file"
    );
}

const SAMPLED: [EffectSiteId; 2] = [STAGE, WRITE_TREE];

const SAMPLING_N: u32 = 8;

const HISTOGRAM: &str = "effects/attempt-residue-histogram.json";

struct Sample {
    argv: Vec<String>,
    after: std::time::Duration,
    ran: Option<std::time::Duration>,
    fired: Option<std::time::Duration>,
    killed: bool,
    failed: Option<i32>,
    class: Option<ObjectResidue>,
    recovered: bool,
}

fn bulk(worktree: &Path) {
    for directory in 0..60 {
        for index in 0..20 {
            write_file(
                &worktree.join(format!("bulk{directory}/f{index}.txt")),
                format!("{directory}-{index}-{}", "x".repeat(2048)).as_bytes(),
            );
        }
    }
}

fn sampled_argv(site: EffectSiteId) -> Vec<String> {
    let fixed = |argv: &[&str]| -> Vec<String> { argv.iter().map(|a| (*a).to_owned()).collect() };
    match site {
        STAGE => fixed(&crate::workspace_manager::WorkspaceManager::CANDIDATE_STAGE_ARGV),
        WRITE_TREE => fixed(&crate::workspace_manager::WorkspaceManager::CANDIDATE_WRITE_TREE_ARGV),
        other => panic!("`{other}` is not one of the two capture commands"),
    }
}

fn populate_for(site: EffectSiteId, worktree: &Path) {
    bulk(worktree);
    if site == WRITE_TREE {
        git(worktree, &["add", "-A"]);
    }
}

fn sample_slot(generation: u32) -> crate::workspace_manager::Slot {
    crate::workspace_manager::Slot::Task {
        key: "sample".to_owned(),
        generation,
    }
}

fn measure_budget(site: EffectSiteId, fixture: &Fixture) -> std::time::Duration {
    const PROBE_SLOTS: [u32; 4] = [9_996, 9_997, 9_998, 9_999];

    let mut measured = Vec::with_capacity(PROBE_SLOTS.len());
    for slot_id in PROBE_SLOTS {
        let probe = sample_slot(slot_id);
        fixture
            .manager
            .write_intent(&mut NoHooks, &probe)
            .expect("probe intent");
        let path = fixture
            .manager
            .add_worktree(&mut NoHooks, &probe, &fixture.head)
            .expect("probe worktree");
        populate_for(site, &path);
        measured.push(time_git(&path, &sampled_argv(site)));
        fixture
            .manager
            .remove_worktree(&mut NoHooks, &probe)
            .expect("remove the probe");
        fixture
            .manager
            .remove_intent(&mut NoHooks, &probe)
            .expect("remove the probe intent");
    }
    median(&measured[1..])
}

fn median(durations: &[std::time::Duration]) -> std::time::Duration {
    let mut sorted = durations.to_vec();
    sorted.sort_unstable();
    sorted[sorted.len() / 2].max(std::time::Duration::from_micros(200))
}

fn sample(site: EffectSiteId) -> Vec<Sample> {
    let fixture = Fixture::created("sampler");
    let budget = measure_budget(site, &fixture);
    let first = sample_once(site, &fixture, budget, 0);
    if first.iter().any(|sample| sample.killed) {
        return first;
    }

    let observed: Vec<std::time::Duration> = first.iter().filter_map(|sample| sample.ran).collect();
    if observed.is_empty() {
        return first;
    }
    sample_once(site, &fixture, median(&observed), SAMPLING_N)
}

fn sample_once(
    site: EffectSiteId,
    fixture: &Fixture,
    budget: std::time::Duration,
    slot_base: u32,
) -> Vec<Sample> {
    let mut samples = Vec::new();

    for run in 0..SAMPLING_N {
        let slot = sample_slot(slot_base + run);
        fixture
            .manager
            .write_intent(&mut NoHooks, &slot)
            .expect("intent");
        let path = fixture
            .manager
            .add_worktree(&mut NoHooks, &slot, &fixture.head)
            .expect("worktree");
        populate_for(site, &path);

        let argv = sampled_argv(site);
        let after = budget.mul_f64(f64::from(run + 1) / f64::from(SAMPLING_N + 1));
        let mut child = KillableGitChild::spawn(&path, &argv);
        let deadline = std::time::Instant::now() + after;
        let mut ran = None;
        while std::time::Instant::now() < deadline {
            if ran.is_none() {
                ran = child.exited();
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        child.kill();
        let status = child.wait();
        // The rung is a delay after the spawn's return, where `deadline` was
        // set, and the child's clocks run from an origin read before the
        // spawn; `spawned` is the spawn's own latency on them. Both readings
        // are brought to the rung's reference: `fired` is then compared with
        // its rung on the clock the rung was set on, and `ran` rebuilds the
        // schedule from what the children ran after the spawn returned. Read
        // from the origin, as they were once it moved before the spawn
        // (`18e75081`), a slow spawn counted toward the rung: the ultra
        // review of `ec87d6ed` (finding 1) paused the spawn one second and
        // removed the deadline loop, and every kill, fired the instant the
        // spawn returned, read 1.0002 s against rungs of 0.66–7.5 ms and
        // passed.
        let spawned = child.spawned();
        let ran = ran.map(|ran| ran.saturating_sub(spawned));
        let fired = child.fired().map(|fired| fired.saturating_sub(spawned));

        let target = ResidueTarget::new(&fixture.base).at(&path);
        let class = classify_object_residue(site, &target).ok();

        fixture
            .manager
            .remove_worktree(&mut NoHooks, &slot)
            .expect("forced removal converges");
        fixture
            .manager
            .remove_intent(&mut NoHooks, &slot)
            .expect("intent removal converges");
        let recovered = !path.exists()
            && !fixture
                .manager
                .worktree_records()
                .expect("records")
                .iter()
                .any(|record| crate::util::same_path(record.path(), &path));

        samples.push(Sample {
            argv,
            after,
            ran,
            fired,
            killed: died_by_kill(&status),
            failed: (!status.success() && !died_by_kill(&status))
                .then(|| status.code())
                .flatten(),
            class,
            recovered,
        });
    }
    samples
}

#[test]
fn sampled_git_add_and_write_tree_child_kills_every_residue_classified_and_recovered() {
    let mut per_site = Vec::new();
    for site in SAMPLED {
        let samples = sample(site);
        assert_eq!(
            samples.len(),
            SAMPLING_N as usize,
            "{site}: one observation per sample"
        );

        let counted = |wanted: ObjectResidue| -> u32 {
            u32::try_from(
                samples
                    .iter()
                    .filter(|sample| sample.class == Some(wanted))
                    .count(),
            )
            .expect("a sample count fits in u32")
        };
        let (none, internal, after) = (
            counted(ObjectResidue::None),
            counted(ObjectResidue::Internal),
            counted(ObjectResidue::After),
        );
        let unclassified = u32::try_from(
            samples
                .iter()
                .filter(|sample| sample.class.is_none())
                .count(),
        )
        .expect("a sample count fits in u32");
        assert_eq!(
            none + internal + after + unclassified,
            SAMPLING_N,
            "{site}: every sample is accounted for by exactly one class"
        );
        assert_eq!(
            unclassified, 0,
            "{site}: an unclassifiable residue is durable state no tabled action recovers"
        );
        assert!(
            samples.iter().all(|sample| sample.recovered),
            "{site}: every sample recovered by its classified action"
        );

        let failed: Vec<Option<i32>> = samples.iter().filter_map(|s| s.failed.map(Some)).collect();
        assert!(
            failed.is_empty(),
            "{site}: a sampled child neither died by the kill nor reached its own successful \
             exit (codes {failed:?}), so what the classifier saw is this fixture's failure"
        );

        let shape: Vec<&Sample> = samples
            .iter()
            .filter(|sample| sample.argv == sampled_argv(site))
            .collect();
        assert_eq!(
            shape.len(),
            SAMPLING_N as usize,
            "{site}: every sample ran this command and not a neighbouring one"
        );
        let delays: Vec<std::time::Duration> = shape.iter().map(|sample| sample.after).collect();
        assert!(
            delays.windows(2).all(|rungs| rungs[0] < rungs[1]),
            "{site}: the N kills must be aimed at N distinct, increasing points through the \
             command, not at one point N times: {delays:?}"
        );

        for sample in &shape {
            let fired = sample.fired.unwrap_or_else(|| {
                panic!(
                    "{site}: a sampled child was never fired at, so no count over these \
                        samples is about kills"
                )
            });
            assert!(
                fired >= sample.after,
                "{site}: a kill fired {fired:?} after its child was spawned, sooner than the \
                 {:?} rung it was aimed at",
                sample.after
            );
        }

        per_site.push((site, none, internal, after, unclassified, samples));
    }
    assert_eq!(per_site.len(), 2, "the two commands sub-prefix (b') names");

    let landed: usize = per_site
        .iter()
        .map(|(_, _, _, _, _, samples)| samples.iter().filter(|sample| sample.killed).count())
        .sum();
    assert!(
        landed > 0,
        "not one of the {} sampled Git children died by the kill — this harness then sampled \
         the residue its commands left when they FINISHED, and every other assertion here \
         accepts that residue. `sample` has already recalibrated from the durations the runs \
         actually took and retried once, so this is the kill failing to land rather than an \
         unrepresentative probe",
        2 * SAMPLING_N
    );

    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(HISTOGRAM);
    let emitted = serde_json::to_string_pretty(&serde_json::json!({
        "note": "decisions.effect_site_inventory.outputs, the observed-class histogram half, \
                 for T-ATTEMPT's capture commands. Written by engine::topology::attempt::tests\
                 ::sampled_git_add_and_write_tree_child_kills_every_residue_classified_and_\
                 recovered on every run. Machine-varying by construction -- which class a \
                 sample lands in is a race between the kill and Git -- so it is emitted here \
                 rather than pinned into effects/residue-classes.json.",
        "sampling_n": SAMPLING_N,
        "sites": per_site
            .iter()
            .map(|(site, none, internal, after, unclassified, samples)| serde_json::json!({
                "site": site.name(),
                "n": SAMPLING_N,
                "none": none,
                "internal": internal,
                "after": after,
                "unclassified": unclassified,
                "killed": samples.iter().filter(|sample| sample.killed).count(),
                "recovered": samples.iter().all(|sample| sample.recovered),
                "ladder_us": samples
                    .iter()
                    .map(|sample| u64::try_from(sample.after.as_micros()).unwrap_or(u64::MAX))
                    .collect::<Vec<_>>(),
            }))
            .collect::<Vec<_>>(),
    }))
    .expect("the histogram serializes");
    write_file(&path, (emitted + "\n").as_bytes());

    let back: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("read the histogram back"))
            .expect("the emitted histogram parses");
    let sites = back["sites"].as_array().expect("a sites array");
    assert_eq!(sites.len(), 2, "one histogram per sampled command");
    for (entry, (site, ..)) in sites.iter().zip(&per_site) {
        assert_eq!(
            entry["site"],
            site.name(),
            "the sites are in sampling order"
        );
        let total = ["none", "internal", "after", "unclassified"]
            .iter()
            .map(|class| entry[*class].as_u64().expect("a count"))
            .sum::<u64>();
        assert_eq!(
            total,
            u64::from(SAMPLING_N),
            "{site}: the written histogram accounts for every sample"
        );
    }
}

fn repair_at(run: &mut Run, base: &str) -> (Dispatched, AttemptPlan) {
    let side = run.fixture.side.clone();
    repair_from(run, base, &side)
}

/// A repair dispatched at `base`, materialized from `source_commit` as its
/// protected candidate.
fn repair_from(run: &mut Run, base: &str, source_commit: &str) -> (Dispatched, AttemptPlan) {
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

fn tree_of(run: &Run, commit: &str) -> String {
    git(
        &run.fixture.base,
        &["rev-parse", &format!("{commit}^{{tree}}")],
    )
}

/// The worker's whole conflict-resolution vocabulary: a file write. It
/// resolves a conflicted file with its file tools and writes the resolution
/// manifest with the same tools; it runs no git command, because an edit
/// profile has none to run (DESIGN §16, §20) and the engine owns git (§4).
fn declare(worktree: &Path, manifest: &str) {
    write_file(
        &worktree.join(crate::workspace_manager::RESOLUTION_MANIFEST),
        manifest.as_bytes(),
    );
}

fn tree_names(worktree: &Path, tree: &str) -> Vec<String> {
    git(worktree, &["ls-tree", "-r", "--name-only", tree])
        .lines()
        .map(str::to_owned)
        .collect()
}

fn unmerged_paths(worktree: &Path) -> Vec<String> {
    let mut paths: Vec<String> = git(worktree, &["diff-files", "--name-only", "--diff-filter=U"])
        .lines()
        .map(str::to_owned)
        .collect();
    paths.sort();
    paths.dedup();
    paths
}

#[test]
fn an_unresolved_conflict_fails_the_capture_before_any_gate_and_a_declared_one_is_staged_by_the_engine()
 {
    use crate::ladder::{FailureKind, FailureOrigin};
    use crate::topology::events::Materialization;
    use crate::workspace_manager::{DELETED_KEYWORD, RESOLUTION_MANIFEST, RESOLVED_KEYWORD};

    let mut run = Run::started("unresolved-conflict");
    let head = run.fixture.head.clone();
    let conflicting = run.commit_with(&head, "c.txt", "not the side's content\n", "c-other");
    let (dispatched, plan) = repair_at(&mut run, &conflicting);
    assert_eq!(dispatched.materialized, Some(Materialization::Conflict));
    let mut process = Process::new();
    let started = context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the repair's attempt starts");

    let mark = run.mark();
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("the capture reads the conflict rather than failing");
    assert_eq!(
        capture.unresolved,
        vec!["c.txt".to_owned()],
        "the worker touched nothing and declared nothing, so the conflicted path is refused"
    );
    assert_eq!(
        run.count_after(mark, STAGE, HookPhase::Before),
        0,
        "nothing was staged: `git add -A` would have recorded the markers as the resolution"
    );
    assert_eq!(run.count_after(mark, WRITE_TREE, HookPhase::Before), 0);
    assert_eq!(
        capture.tree,
        tree_of(&run, &conflicting),
        "an unresolved capture names the tree the worktree started from"
    );
    assert!(
        git(&dispatched.worktree, &["ls-files", "--unmerged"])
            .lines()
            .count()
            >= 2,
        "and leaves the index unmerged"
    );

    let diff = run
        .fixture
        .manager
        .candidate_diff(&dispatched.slot, &capture.parent, &capture.tree)
        .expect("diff");
    let assessed = context!(run, process)
        .assess(
            dispatched.site(),
            &plan,
            &started,
            &capture,
            &diff,
            crate::ir::TaskKind::Fix,
        )
        .expect("assessed");
    let failure = assessed
        .failure
        .clone()
        .expect("an unresolved conflict fails the attempt before any gate");
    assert_eq!(failure.kind, FailureKind::AgentError);
    assert_eq!(failure.origin, FailureOrigin::Worker);
    assert!(
        failure.reason.contains("c.txt") && failure.reason.contains("unresolved"),
        "the failure names the paths: {}",
        failure.reason
    );
    let feedback = failure.feedback.clone().unwrap_or_default();
    assert!(
        feedback.contains(RESOLUTION_MANIFEST)
            && feedback.contains(&format!("`{RESOLVED_KEYWORD} <path>`"))
            && feedback.contains(&format!("`{DELETED_KEYWORD} <path>`"))
            && feedback.contains("Run no git command"),
        "the worker is told what to do next time — resolve with file tools and declare in the \
         manifest, never a git command: {feedback}"
    );
    assert!(
        !feedback.contains("git add") && !feedback.contains("git rm"),
        "no worker can run either (PR #249, second round): {feedback}"
    );

    let review_inputs = run.review_inputs();
    let judgement = context!(run, process)
        .judge(
            dispatched.site(),
            &plan,
            Judging {
                run: &started,
                capture: &capture,
                assessed: &assessed,
            },
            &review_inputs,
            &|pass| crate::review::ReviewInvocations {
                pass: started.identities.review_pass(pass, 0),
                reask: started.identities.review_reask(pass, 0),
            },
        )
        .expect("judged");
    assert!(
        judgement.gates.is_empty() && judgement.reviews.is_empty(),
        "no gate and no reviewer ran on an unresolved capture"
    );
    assert_eq!(
        run.runner.ran().len(),
        1,
        "the worker was the only process: {:?}",
        run.runner.ran()
    );

    write_file(
        &dispatched.worktree.join("c.txt"),
        b"resolved by the worker\n",
    );
    let mark = run.mark();
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("an edited but undeclared conflict still captures as unresolved");
    assert_eq!(
        capture.unresolved,
        vec!["c.txt".to_owned()],
        "a file rewritten without its markers is still an unmerged index entry until the \
         worker declares it resolved: the rule is the index's and the manifest's, not the \
         file's — a `-merge` binary resolved keep-ours is byte-identical to one abandoned"
    );
    assert_eq!(run.count_after(mark, STAGE, HookPhase::Before), 0);

    declare(&dispatched.worktree, "resolved c.txt\n");
    let mark = run.mark();
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("a declared resolution captures");
    assert!(
        capture.unresolved.is_empty(),
        "the engine staged the resolution the worker declared"
    );
    assert_eq!(
        run.count_after(mark, STAGE, HookPhase::After),
        1,
        "one `Object.CandidateStage` execution: the declared `git add` and the `add -A` are \
         children of the same funnel invocation"
    );
    assert_eq!(
        git(&dispatched.worktree, &["ls-files", "--unmerged"]),
        "",
        "and the index holds no unmerged entry any more"
    );
    assert_eq!(
        git(
            &dispatched.worktree,
            &["cat-file", "-p", &format!("{}:c.txt", capture.tree)]
        ),
        "resolved by the worker",
        "the captured tree carries the resolution"
    );
    let names = tree_names(&dispatched.worktree, &capture.tree);
    assert!(
        !names.iter().any(|name| name == RESOLUTION_MANIFEST),
        "the manifest is the engine's protocol file, never part of a candidate: {names:?}"
    );
    assert!(
        !dispatched.worktree.join(RESOLUTION_MANIFEST).exists(),
        "and the capture that acted on it consumed it: a declaration is applied once"
    );
    assert!(process.balances());
    run.replay_twice_equal();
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

const FOUR_PATHS: [&str; 4] = ["c.bin", "c.txt", "d.txt", "m8.txt"];

fn four_shape_conflict(run: &mut Run) -> (Dispatched, AttemptPlan) {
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
fn retry_in_place(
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
fn blob_in(worktree: &Path, tree: &str, path: &str) -> Vec<u8> {
    crate::workspace_manager::fixture::git_out(
        worktree,
        &["cat-file", "-p", &format!("{tree}:{path}")],
    )
    .stdout
}

#[test]
fn a_retained_retry_reads_the_manifest_while_the_index_holds_what_a_capture_resolved() {
    let mut run = Run::started("retained-governed");
    let head = run.fixture.head.clone();
    let conflicting = run.commit_with(&head, "c.txt", "other side\n", "governed-other");
    let (dispatched, plan) = repair_at(&mut run, &conflicting);
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the repair's first attempt starts");
    write_file(&dispatched.worktree.join("c.txt"), b"first resolution\n");
    declare(&dispatched.worktree, "resolved c.txt\n");
    let first = context!(run, process)
        .capture(dispatched.site())
        .expect("the first capture");
    assert!(first.unresolved.is_empty());
    assert!(
        !dispatched
            .worktree
            .join(crate::workspace_manager::RESOLUTION_MANIFEST)
            .exists(),
        "consumed by the capture that acted on it"
    );

    // A manifest the grammar refuses, in the retry: the index still holds the
    // resolved entry, so the manifest is read and the capture refuses,
    // staging nothing — the malformed-manifest promise, in the one further
    // state it holds in (PR #249's third-round manifest-contract review,
    // finding 6, asked for the condition to be stated).
    let _second_attempt = retry_in_place(&mut run, &mut process, &dispatched, &first.tree, 2);
    write_file(&dispatched.worktree.join("c.txt"), b"second resolution\n");
    declare(&dispatched.worktree, "fixed c.txt\n");
    let mark = run.mark();
    let refused = context!(run, process)
        .capture(dispatched.site())
        .expect("a refusal is a capture, not an error");
    assert_eq!(refused.unresolved.len(), 2, "{:?}", refused.unresolved);
    assert_eq!(refused.unresolved[0], "c.txt");
    assert!(
        refused.unresolved[1].contains("line 1 of"),
        "{:?}",
        refused.unresolved
    );
    assert_eq!(run.count_after(mark, STAGE, HookPhase::After), 0);
    assert_eq!(refused.tree, tree_of(&run, &conflicting));
    assert_eq!(
        git(&dispatched.worktree, &["show", ":c.txt"]),
        "first resolution",
        "nothing was staged"
    );
    assert!(
        dispatched
            .worktree
            .join(crate::workspace_manager::RESOLUTION_MANIFEST)
            .is_file(),
        "a manifest the capture refuses stays for the worker to correct"
    );

    // The worker corrects the manifest: the resolution is re-staged with the
    // content the file now holds, and the manifest consumed.
    declare(&dispatched.worktree, "resolved c.txt\n");
    let revised = context!(run, process)
        .capture(dispatched.site())
        .expect("the corrected manifest captures");
    assert!(revised.unresolved.is_empty());
    assert_eq!(
        git(&dispatched.worktree, &["show", ":c.txt"]),
        "second resolution"
    );
    assert!(
        !dispatched
            .worktree
            .join(crate::workspace_manager::RESOLUTION_MANIFEST)
            .exists()
    );

    // No manifest, and the entry still governed: what the manifest does not
    // name is left to the ordinary `add -A`, which stages the file's new
    // content like any path's. Nothing is preserved from the previous capture
    // (PR #249's fourth-round record review, finding 1, found the notes and
    // the record promising that it was).
    write_file(&dispatched.worktree.join("c.txt"), b"third resolution\n");
    let plain = context!(run, process)
        .capture(dispatched.site())
        .expect("no manifest, nothing unmerged: an ordinary capture");
    assert!(plain.unresolved.is_empty());
    assert_eq!(
        blob_in(&dispatched.worktree, &plain.tree, "c.txt"),
        b"third resolution\n"
    );
    assert!(process.balances());
    run.replay_twice_equal();
}

#[test]
fn a_declaration_in_another_case_is_refused_and_the_checkout_says_whether_it_named_the_file() {
    // `Dir/C.txt` conflicted. On a case-insensitive filesystem `dir/c.txt`
    // is that file; on a case-sensitive one it is nothing. The rule is the
    // same on both: the pair is a contradiction, the lone respelling names
    // nothing the index spells that way, and each is refused with the
    // index's spelling (PR #249's third-round manifest-contract review,
    // finding 3, whose filesystem half was reasoned; this test establishes it
    // on each platform the suite runs on).
    let mut run = Run::started("case-alias");
    let head = run.fixture.head.clone();
    let ancestor = run.commit_with(&head, "Dir/C.txt", "shared\n", "case-shared");
    let base = run.commit_with(&ancestor, "Dir/C.txt", "published\n", "case-published");
    let source = run.commit_with(&ancestor, "Dir/C.txt", "candidate\n", "case-candidate");
    let (dispatched, plan) = repair_from(&mut run, &base, &source);
    assert_eq!(unmerged_paths(&dispatched.worktree), ["Dir/C.txt"]);
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the repair's attempt starts");
    let folds_case = dispatched.worktree.join("dir").join("c.txt").is_file();
    assert_eq!(
        folds_case,
        cfg!(any(windows, target_os = "macos")),
        "whether `dir/c.txt` names the conflicted `Dir/C.txt` is the checkout's filesystem's \
         answer, and this records it for the platform the suite runs on: Windows and macOS \
         fold case, Linux does not; a checkout on a volume that answers otherwise is not one \
         CI runs on"
    );
    write_file(
        &dispatched.worktree.join("Dir").join("C.txt"),
        b"resolved\n",
    );

    declare(
        &dispatched.worktree,
        "resolved Dir/C.txt\ndeleted dir/c.txt\n",
    );
    let mark = run.mark();
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("a refusal is a capture");
    assert_eq!(
        capture.unresolved,
        vec![
            "Dir/C.txt (declared `resolved`, and `deleted` as `dir/c.txt`, a spelling that \
             differs only by case)"
                .to_owned()
        ],
        "the pair is refused whether or not the filesystem reads it as one file (here it {})",
        if folds_case { "does" } else { "does not" }
    );
    assert_eq!(run.count_after(mark, STAGE, HookPhase::After), 0);
    assert_eq!(unmerged_paths(&dispatched.worktree), ["Dir/C.txt"]);

    declare(&dispatched.worktree, "resolved dir/c.txt\n");
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("a refusal is a capture");
    assert_eq!(
        capture.unresolved,
        vec![
            "Dir/C.txt (declared `resolved` only as `dir/c.txt`, which differs from the \
             index's spelling by case alone; spell the path as the index does)"
                .to_owned()
        ]
    );
    assert_eq!(run.count_after(mark, STAGE, HookPhase::After), 0);

    declare(&dispatched.worktree, "resolved Dir/C.txt\n");
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("the index's spelling captures");
    assert!(capture.unresolved.is_empty());
    assert_eq!(
        blob_in(&dispatched.worktree, &capture.tree, "Dir/C.txt"),
        b"resolved\n"
    );
    assert!(process.balances());

    // Unicode normalization forms are not folded: the boundary
    // `PR249-MANIFEST-NORMALIZATION-ALIAS` records. `café.txt` (composed)
    // conflicted; the decomposed spelling names that file on a
    // normalization-insensitive volume (macOS) and nothing elsewhere, and the
    // engine reads it as nothing everywhere: the pair is not refused and the
    // composed declaration is staged. This pins the boundary so that folding
    // it moves this test with it.
    let mut run = Run::started("normalization-alias");
    let head = run.fixture.head.clone();
    let composed = "caf\u{e9}.txt";
    let decomposed = "cafe\u{301}.txt";
    let ancestor = run.commit_with(&head, composed, "shared\n", "nfc-shared");
    let base = run.commit_with(&ancestor, composed, "published\n", "nfc-published");
    let source = run.commit_with(&ancestor, composed, "candidate\n", "nfc-candidate");
    let (dispatched, plan) = repair_from(&mut run, &base, &source);
    assert_eq!(
        run.fixture
            .manager
            .unresolved_conflicts(&dispatched.slot)
            .expect("the unmerged read"),
        [composed]
    );
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the repair's attempt starts");
    let folds_normalization = dispatched.worktree.join(decomposed).is_file();
    assert_eq!(
        folds_normalization,
        cfg!(target_os = "macos"),
        "whether the decomposed spelling names the composed file is the checkout's \
         filesystem's answer, recorded for the platform the suite runs on"
    );
    write_file(&dispatched.worktree.join(composed), b"resolved\n");
    declare(
        &dispatched.worktree,
        &format!("resolved {composed}\ndeleted {decomposed}\n"),
    );
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("capture");
    assert!(
        capture.unresolved.is_empty(),
        "the boundary: a normalization-form respelling is not read as an alias, so the \
         pair is not refused (the filesystem here {} read the two as one file): {:?}",
        if folds_normalization {
            "did"
        } else {
            "did not"
        },
        capture.unresolved
    );
    assert_eq!(
        blob_in(&dispatched.worktree, &capture.tree, composed),
        b"resolved\n"
    );
    assert!(process.balances());
}

#[test]
fn a_case_alias_is_read_per_character_so_a_final_sigma_hides_no_contradiction() {
    // `ΟΣ` conflicted, and the manifest declares it `resolved` beside
    // `deleted οσ`. The two are an ordinary capital/small pair — one file on
    // Windows, measured on the guest — but `str::to_lowercase` is contextual
    // and turns the final `Σ` into `ς`, so at `b2946956` the fold read the
    // pair as different names and production capture staged the resolution
    // with the contradictory deletion ignored (PR #249's fourth-round
    // manifest-contract and adequacy reviews, `ΟΣ`/`οσ` and `AΣ`/`aσ`; a
    // Unicode-to-ASCII mutation of the fold survived every scoped test). The
    // fold is per character now, and this test is what that mutation fails.
    let upper = "\u{39f}\u{3a3}";
    let lower = "\u{3bf}\u{3c3}";
    assert_ne!(
        upper.to_lowercase(),
        lower.to_lowercase(),
        "the contextual fold makes the pair unequal, which is the defect"
    );
    let mut run = Run::started("sigma-alias");
    let head = run.fixture.head.clone();
    let ancestor = run.commit_with(&head, upper, "shared\n", "sigma-shared");
    let base = run.commit_with(&ancestor, upper, "published\n", "sigma-published");
    let source = run.commit_with(&ancestor, upper, "candidate\n", "sigma-candidate");
    let (dispatched, plan) = repair_from(&mut run, &base, &source);
    // The production read, not `unmerged_paths`: `diff-files --name-only`
    // quotes a non-ASCII path under `core.quotePath`.
    let unmerged = || {
        run.fixture
            .manager
            .unresolved_conflicts(&dispatched.slot)
            .expect("the unmerged read")
    };
    assert_eq!(unmerged(), [upper]);
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the repair's attempt starts");
    let folds_case = dispatched.worktree.join(lower).is_file();
    assert_eq!(
        folds_case,
        cfg!(any(windows, target_os = "macos")),
        "whether `οσ` names the conflicted `ΟΣ` is the checkout's filesystem's answer, \
         recorded for the platform the suite runs on: the Windows guest said it does"
    );
    write_file(&dispatched.worktree.join(upper), b"resolved\n");
    declare(
        &dispatched.worktree,
        &format!("resolved {upper}\ndeleted {lower}\n"),
    );
    let mark = run.mark();
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("a refusal is a capture");
    assert_eq!(
        capture.unresolved,
        vec![format!(
            "{upper} (declared `resolved`, and `deleted` as `{lower}`, a spelling that \
             differs only by case)"
        )],
        "the pair is refused whether or not the filesystem reads it as one file (here it {})",
        if folds_case { "does" } else { "does not" }
    );
    assert_eq!(run.count_after(mark, STAGE, HookPhase::After), 0);
    assert_eq!(unmerged(), [upper]);

    declare(&dispatched.worktree, &format!("resolved {lower}\n"));
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("a refusal is a capture");
    assert_eq!(
        capture.unresolved,
        vec![format!(
            "{upper} (declared `resolved` only as `{lower}`, which differs from the index's \
             spelling by case alone; spell the path as the index does)"
        )]
    );
    assert_eq!(run.count_after(mark, STAGE, HookPhase::After), 0);

    declare(&dispatched.worktree, &format!("resolved {upper}\n"));
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("the index's spelling captures");
    assert!(capture.unresolved.is_empty());
    assert_eq!(
        blob_in(&dispatched.worktree, &capture.tree, upper),
        b"resolved\n"
    );
    assert!(process.balances());
}

#[test]
fn the_registration_notes_keep_an_invocation_whose_process_is_unresolved() {
    const SOURCE: &str = include_str!("judge.rs");
    const ANCHOR: &str = "pub fn execute(";

    let before = SOURCE
        .split_once(ANCHOR)
        .unwrap_or_else(|| panic!("attempt/judge.rs carries no {ANCHOR:?}"))
        .0;
    let before = before.rsplit_once('\n').map_or("", |(head, _)| head);
    let execute = before
        .lines()
        .rev()
        .take_while(|line| {
            let t = line.trim_start();
            t.starts_with("///") || t.starts_with("//")
        })
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|line| {
            let t = line.trim_start();
            t.strip_prefix("///")
                .or_else(|| t.strip_prefix("//"))
                .unwrap_or(t)
        })
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    for pin in [
        "failed with its process unresolved, which keeps the registration running and its pair \
         held until this process exits",
        "settles nothing: `InvocationLedger::end` keeps the registration running and its pair held \
         until this process exits",
    ] {
        assert!(
            execute.contains(pin),
            "the registration protocol must state that an unresolved invocation is kept; looked \
             for {pin:?} in:\n{execute}"
        );
    }
    for retired in [
        "end it completed or cancelled: the ending releases the pair",
        "both of its answers settle",
    ] {
        assert!(
            !execute.contains(retired),
            "the retired promise that every Runner outcome settles the registration must not come \
             back — `InvocationLedger::end` keeps an unresolved invocation; found {retired:?} \
             in:\n{execute}"
        );
    }
}

struct ActAtPhase<'a> {
    inner: &'a mut crate::engine::topology::scaffold::Hooks,
    at: (EffectSiteId, HookPhase),
    act: Option<Box<dyn FnOnce()>>,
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

#[cfg(unix)]
const SEAM_ROOT: &str = "UPSTROKE_REVIEW_SEAM_ROOT";
#[cfg(unix)]
const SEAM_ROW: &str = "UPSTROKE_REVIEW_SEAM_ROW";

#[cfg(unix)]
#[test]
fn the_review_input_seams_methods_read_a_slot_as_a_slot_and_the_checkout_as_the_checkout() {
    let tree = crate::workspace_manager::fixture::scratch("review-seam-d1");
    let root = tree.path();
    let enclosing = root.join("A");
    let work = enclosing.join("work");
    let selected = root.join("B.git");
    let identity = [
        "-c",
        "user.name=upstroke tests",
        "-c",
        "user.email=tests@upstroke.local",
    ];
    write_file(&enclosing.join("README.md"), b"A\n");
    write_file(&work.join("shared.txt"), b"base\n");
    git(&enclosing, &["init", "-q", "-b", "main"]);
    git(&enclosing, &["add", "-A"]);
    git(
        &enclosing,
        &[&identity[..], &["commit", "-q", "-m", "A"]].concat(),
    );
    write_file(&work.join("shared.txt"), b"user-staged\n");
    git(&enclosing, &["add", "work/shared.txt"]);
    write_file(&work.join("shared.txt"), b"base\n");
    let selection = |command: &[&str]| {
        let mut args: Vec<&std::ffi::OsStr> = vec![
            std::ffi::OsStr::new("--git-dir"),
            selected.as_os_str(),
            std::ffi::OsStr::new("--work-tree"),
            work.as_os_str(),
        ];
        args.extend(identity.iter().map(std::ffi::OsStr::new));
        args.extend(command.iter().map(std::ffi::OsStr::new));
        crate::workspace_manager::fixture::git_os(&work, &args)
    };
    selection(&["init", "-q", "-b", "main"]);
    selection(&["add", "shared.txt"]);
    selection(&["commit", "-q", "-m", "B: initial"]);
    crate::workspace_manager::fixture::create_dir(&root.join("private"));
    let enclosing_index = std::fs::read(enclosing.join(".git").join("index")).expect("A's index");
    let ended = crate::agent::proc::test_support::run_test_isolated(
        "engine::topology::attempt::tests::review_seam_rows_helper",
        &[
            ("GIT_DIR", selected.as_os_str()),
            ("GIT_WORK_TREE", work.as_os_str()),
            (SEAM_ROOT, root.as_os_str()),
            (SEAM_ROW, std::ffi::OsStr::new("slot and checkout")),
        ],
        std::time::Duration::from_secs(180),
    );
    let mut failures: Vec<String> = Vec::new();
    if !(ended.status.is_some_and(|status| status.success()) && ended.stdout.contains("1 passed")) {
        failures.push(format!(
            "the slot and checkout rows under D1's names: {ended}"
        ));
    }
    if std::fs::read(enclosing.join(".git").join("index")).expect("A's index") != enclosing_index {
        failures.push("the enclosing repository's index was written".to_owned());
    }

    let run = Run::started("review-seam-driver");
    let base = run.fixture.base.clone();
    let base_index = std::fs::read(base.join(".git").join("index")).expect("the run's index");
    let ended = crate::agent::proc::test_support::run_test_isolated(
        "engine::topology::attempt::tests::review_seam_rows_helper",
        &[
            ("GIT_DIR", base.join(".git").as_os_str()),
            ("GIT_WORK_TREE", base.as_os_str()),
            (SEAM_ROOT, run.fixture.root.as_os_str()),
            (SEAM_ROW, std::ffi::OsStr::new("driver")),
        ],
        std::time::Duration::from_secs(180),
    );
    if !(ended.status.is_some_and(|status| status.success()) && ended.stdout.contains("1 passed")) {
        failures.push(format!(
            "the driver row under the run's own selected names: {ended}"
        ));
    }
    match std::fs::read(base.join(".git").join("index")) {
        Ok(bytes) if bytes != base_index => {
            failures.push("the started checkout's index was written".to_owned());
        }
        Ok(_) => {}
        Err(error) => failures.push(format!(
            "the started checkout's index is unreadable after the driver row: {error}"
        )),
    }
    drop(run);
    assert!(
        failures.is_empty(),
        "{} failure(s):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn review_seam_rows_helper() {
    let Some(root) = std::env::var_os(SEAM_ROOT).map(PathBuf::from) else {
        return;
    };
    let row = std::env::var(SEAM_ROW).expect("the row");
    if row == "driver" {
        let mut run = Run::adopt(root);
        let dispatched = run.dispatch(ALPHA, 0);
        let plan = run.attempt_plan(ALPHA, 1);
        let mut process = Process::new();
        let started = context!(run, process)
            .start(dispatched.site(), &plan)
            .expect("the attempt starts");
        agent_edits(&dispatched.worktree);
        let capture = context!(run, process)
            .capture(dispatched.site())
            .expect("capture");
        let review_inputs = run.review_inputs();
        let assessed = context!(run, process)
            .assess(
                dispatched.site(),
                &plan,
                &started,
                &capture,
                &review_inputs.diff,
                crate::ir::TaskKind::Implement,
            )
            .expect("the driver's review-input check in the slot runs");
        assert!(
            assessed.failure.is_none(),
            "the driver's assessment finds no review-input failure: {:?}",
            assessed.failure
        );
        std::mem::forget(run);
        return;
    }
    let work = root.join("A").join("work");
    let selected_index = root.join("B.git").join("index");
    let head = git(&work, &["rev-parse", "HEAD"]);
    let manager = crate::workspace_manager::WorkspaceManager::derive(
        &work,
        &root.join("private"),
        crate::workspace_manager::fixture::RUN_ID,
        "inc-seam",
    )
    .expect("derive under D1's names");
    manager
        .create_execution_root(&mut NoHooks)
        .expect("the execution root");
    let slot = crate::workspace_manager::Slot::Task {
        key: "seam".to_owned(),
        generation: 1,
    };
    manager
        .write_intent(&mut NoHooks, &slot)
        .expect("the slot's intent");
    let path = manager
        .add_worktree(&mut NoHooks, &slot, &head)
        .expect("a slot made from the base");
    let before = std::fs::read(&selected_index).expect("B.git's index");
    agent_edits(&path);
    manager
        .candidate_stage(&mut NoHooks, &slot, &[])
        .expect("the capture stages");
    let tree = manager
        .candidate_write_tree(&mut NoHooks, &slot)
        .expect("the capture writes its tree");
    let policy = crate::engine::attempt::LegacyReviewInputPolicy;
    let mut failures: Vec<String> = Vec::new();
    let in_slot = policy.problem_in_work_tree(&path, manager.base(), &tree);
    if !matches!(in_slot, Ok(None)) {
        failures.push(format!(
            "the slot row: the seam reads a slot as {in_slot:?}"
        ));
    }
    if std::fs::read(&selected_index).expect("B.git's index") != before {
        failures.push("the slot row: the slot's work wrote B.git's index".to_owned());
    }
    write_file(
        &work.join("shared.txt"),
        b"edited at the started checkout\n",
    );
    let captured = crate::workspace::Workspace::open(&work)
        .and_then(|checkout| checkout.capture_candidate())
        .expect("a capture at the started checkout");
    let at_checkout = policy.problem(&work, &captured.tree_oid);
    if !matches!(at_checkout, Ok(None)) {
        failures.push(format!(
            "the checkout row: the seam reads the started checkout as {at_checkout:?}"
        ));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[cfg(test)]
mod conflicts;
#[cfg(test)]
mod kills;
#[cfg(test)]
mod lifecycle;
#[cfg(test)]
mod manifests;
