use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::oneshot;

use super::*;
use crate::engine::topology::attempt::{AttemptPlans, ReviewInputPolicy};
use crate::engine::topology::identity::{AttemptIdentities, SlotLimits};
use crate::engine::topology::scaffold::{
    RecordingRunner, Wide, WidePlans, WideTask, wide_responder,
};
use crate::events::RunOutcome;
use crate::runner::Runner;
use crate::runner::invocation::AttemptRole;
use crate::topology::events::{AttemptNumber, GenerationId, TopologyEvent, TopologyEventBody};
use crate::topology::fold::{RunState, TopologyFold};
use crate::workspace_manager::WorkspaceManager;

#[cfg(test)]
mod boundaries;
#[cfg(test)]
mod budget_halt;
#[cfg(test)]
mod closures;
#[cfg(test)]
mod containers;
#[cfg(test)]
mod hosted;
#[cfg(test)]
mod interleaving;
#[cfg(test)]
mod reaper;
#[cfg(test)]
mod recovery;
#[cfg(test)]
mod registry_tears;
#[cfg(test)]
mod reviews;
#[cfg(test)]
mod scheduling;
#[cfg(test)]
mod staging;
#[cfg(test)]
mod staging_harness;
#[cfg(test)]
mod subprocesses;
#[cfg(test)]
mod verification_harness;

use self::budget_halt::{
    TIGHT, attempt_level, attempt_level_problems, canonical, dispatched_bases, final_tree, key_of,
    planted_settlement, settled_but,
};
pub(super) use self::registry_tears::*;
use self::reviews::CasFailing;
pub(super) use self::reviews::FailingOnce;
pub(super) use self::scheduling::Scheduler;
use self::scheduling::{
    BINDING, Script, Seeded, attempt_key, drive_watching, forged, gate_snapshot_names, holding,
    released, role_of, scheduled_here, shutdown_at_first_point, snapshot_names, worker,
};
pub(super) use self::staging_harness::*;
pub(super) use self::subprocesses::*;
pub(super) use self::verification_harness::*;

const BOUND: Duration = Duration::from_secs(120);

fn drive(
    wide: &mut Wide,
    observer: Option<&mut dyn Quiescence>,
) -> Result<Progress, UpstrokeError> {
    let mut hooks = wide.env.hooks();
    let pipelines = wide.env.pipelines();
    wide.run
        .run_concurrently(&wide.env.seams(), &pipelines, &mut hooks, observer)
}

fn outcome_of(progress: &Progress) -> RunOutcome {
    match progress {
        Progress::Finished { outcome, .. } => outcome.clone(),
        other => panic!("the run did not finish: {other:?}"),
    }
}

fn position(kinds: &[&str], kind: &str, nth: usize) -> usize {
    kinds
        .iter()
        .enumerate()
        .filter(|(_, seen)| **seen == kind)
        .nth(nth)
        .map(|(index, _)| index)
        .unwrap_or_else(|| panic!("no `{kind}` number {nth} in {kinds:?}"))
}

fn kinds_of(events: &[TopologyEvent]) -> Vec<&'static str> {
    events.iter().map(|event| event.body.kind()).collect()
}

fn count(events: &[TopologyEvent], kind: &str) -> usize {
    events
        .iter()
        .filter(|event| event.body.kind() == kind)
        .count()
}

fn replay_equals_live(wide: &Wide) {
    let replayed = TopologyFold::replay(wide.env.inputs.clone(), &wide.env.durable_events())
        .expect("the log replays");
    assert_eq!(
        replayed.state(),
        wide.run.fold().state(),
        "the live fold and a replay of its own log disagree"
    );
}

struct Declining;

impl crate::interaction::AnswerSource for Declining {
    fn id(&self) -> &'static str {
        "declining"
    }

    fn resolve(&self, _question: &crate::ir::Question) -> Result<crate::ir::Answer, UpstrokeError> {
        Ok(crate::ir::Answer::Declined)
    }

    fn poll(&self, _question: &crate::ir::Question) -> Result<crate::ir::Answer, UpstrokeError> {
        Ok(crate::ir::Answer::Declined)
    }
}

fn three() -> [WideTask; 3] {
    [
        WideTask::independent("alpha"),
        WideTask::independent("beta"),
        WideTask::independent("gamma"),
    ]
}

fn halting_on_gamma(tag: &str) -> Wide {
    let tasks = three();
    let runner = RecordingRunner::new().answering(
        crate::engine::topology::scaffold::wide_responder_asking(&tasks, &[], &[2]),
    );
    runner.hold();
    let mut wide = Wide::started_with(tag, &tasks, 3, WidePlans::default(), runner);
    wide.env.adapters =
        std::sync::Arc::new(crate::engine::topology::scaffold::ScaffoldAdapters::echoing());
    wide.env.answers = std::sync::Arc::new(Declining);
    wide.env.halts_run = true;
    wide
}

fn kinds_of_log(wide: &Wide) -> Vec<&'static str> {
    kinds_of(&wide.env.durable_events())
}

fn coordinator_of<'s>(
    run: &'s mut TopologyRun,
    seams: &'s RunSeams<'s>,
    hooks: &'s mut dyn TopologyHooks,
    pipelines: &'s PipelineSeams,
    live: BTreeMap<PipelineId, Live>,
) -> Coordinator<'s> {
    let (outbox, inbox) = mpsc::unbounded_channel();
    let (injector, injected) = mpsc::unbounded_channel();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .build()
        .expect("a runtime");
    Coordinator {
        run,
        seams,
        hooks,
        pipelines,
        observer: None,
        leases: Vec::new(),
        live,
        replies: BTreeMap::new(),
        gate: SnapshotGate::default(),
        next: 1,
        in_verify: None,
        arrived: None,
        abandoned: None,
        charged: None,
        interrupt: None,
        cancelled_work: closure::Cancelled::none(),
        unresolved: Vec::new(),
        buffer: Vec::new(),
        arrivals: 0,
        deferred: VecDeque::new(),
        wakes: 0,
        ledger: crate::util::DurabilityLedger::off(),
        refusal: None,
        handles: Vec::new(),
        timer: Timer::start(outbox.clone()).expect("the wait timer starts"),
        inbox,
        outbox,
        injected,
        injector: Injector(injector),
        runtime,
    }
}

#[cfg(unix)]
struct RequiresAFailingFilter {
    base: PathBuf,
    info: PathBuf,
    remaining: std::sync::atomic::AtomicUsize,
}

#[cfg(unix)]
impl ReviewInputPolicy for RequiresAFailingFilter {
    fn problem(
        &self,
        worktree: &std::path::Path,
        _tree: &str,
    ) -> Result<Option<String>, UpstrokeError> {
        let verifying = worktree.parent().and_then(std::path::Path::file_name)
            == Some(std::ffi::OsStr::new("merge"));
        if verifying
            && self
                .remaining
                .compare_exchange(
                    1,
                    0,
                    std::sync::atomic::Ordering::SeqCst,
                    std::sync::atomic::Ordering::SeqCst,
                )
                .is_ok()
        {
            crate::workspace_manager::fixture::write_file(
                &self.info.join("attributes"),
                b"* filter=b329fails\n",
            );
            for (key, value) in [
                ("filter.b329fails.smudge", "false"),
                ("filter.b329fails.clean", "cat"),
                ("filter.b329fails.required", "true"),
            ] {
                crate::workspace_manager::fixture::git(&self.base, &["config", key, value]);
            }
        }
        Ok(None)
    }
}

fn arming_on(
    runner: &RecordingRunner,
    harness: std::sync::Arc<std::sync::Mutex<crate::topology::effects::HookHarness>>,
    point: crate::topology::effects::SubEffectPoint,
) -> Scheduler<'_> {
    Scheduler::scripted(
        runner,
        Box::new(move |view: &Quiescent<'_>| {
            let alpha = released(view, |invocation| attempt_key(invocation) == Some(0))?;
            if let Release::Invocation(invocation) = &alpha {
                if matches!(role_of(invocation), Some(AttemptRole::ReviewPass(_))) {
                    harness
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .arm(
                            crate::topology::effects::EffectSiteId::Event(
                                crate::topology::effects::EventSite::Append,
                            ),
                            point,
                            crate::topology::effects::InjectionMode::ErrorReturn,
                        )
                        .expect("the Event append supports an error return here");
                }
            }
            Some(alpha)
        }),
    )
}

struct HaltArming {
    inner: crate::engine::topology::seams::HarnessTopologyHooks,
    harness: std::sync::Arc<std::sync::Mutex<crate::topology::effects::HookHarness>>,
    point: crate::topology::effects::SubEffectPoint,
    mode: crate::topology::effects::InjectionMode,
    armed: bool,
}

impl HaltArming {
    fn over(
        wide: &Wide,
        point: crate::topology::effects::SubEffectPoint,
        mode: crate::topology::effects::InjectionMode,
    ) -> Self {
        Self {
            inner: wide.env.hooks(),
            harness: std::sync::Arc::clone(&wide.env.harness),
            point,
            mode,
            armed: false,
        }
    }
}

impl TopologyHooks for HaltArming {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        self.inner.effects()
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

    fn folded(&mut self, fold: &TopologyFold, events: &[TopologyEvent]) {
        self.inner.folded(fold, events);
        if !self.armed && fold.halted_at().is_some() {
            self.armed = true;
            self.harness
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .arm(
                    crate::topology::effects::EffectSiteId::Event(
                        crate::topology::effects::EventSite::Append,
                    ),
                    self.point,
                    self.mode,
                )
                .expect("the Event append supports the mode at the point");
        }
    }
}

fn durable_halting_on_gamma(tag: &str) -> Wide {
    let tasks = three();
    let runner = RecordingRunner::new().answering(
        crate::engine::topology::scaffold::wide_responder_asking(&tasks, &[], &[2]),
    );
    runner.hold();
    let mut wide = Wide::durable(tag, &tasks, 3, WidePlans::default(), runner);
    halting(&mut wide.env);
    wide
}

fn halting(env: &mut crate::engine::topology::scaffold::WideEnv) {
    env.adapters =
        std::sync::Arc::new(crate::engine::topology::scaffold::ScaffoldAdapters::echoing());
    env.answers = std::sync::Arc::new(Declining);
    env.halts_run = true;
}

fn gamma_first(runner: &RecordingRunner) -> Scheduler<'_> {
    Scheduler::scripted(
        runner,
        Box::new(|view: &Quiescent<'_>| {
            released(view, |invocation| worker(invocation) == Some(TaskKey(2)))
        }),
    )
}

fn finish_resumed_halted(
    wide: Wide,
    tag: &str,
) -> (crate::engine::topology::recover::Recovered, Wide) {
    let tasks = three();
    let (recovered, mut resumed) = wide
        .resume(
            "inc-2",
            RecordingRunner::new().answering(wide_responder(&tasks, &[])),
            crate::engine::topology::select::Ceiling::unlimited(),
        )
        .unwrap_or_else(|error| panic!("{tag}: the next process resumes: {error}"));
    let progress = drive(&mut resumed, None).unwrap_or_else(|error| panic!("{tag}: {error}"));
    assert_eq!(
        outcome_of(&progress),
        RunOutcome::Halted,
        "{tag}: the next process repeats the closure from the surviving prefix"
    );
    (recovered, resumed)
}

fn ends_once_halted(wide: &Wide, tag: &str) {
    let events = wide.env.durable_events();
    let ends: Vec<&TopologyEvent> = events
        .iter()
        .filter(|event| event.body.kind() == "run_finished")
        .collect();
    assert_eq!(ends.len(), 1, "{tag}: exactly one end");
    let kinds = kinds_of(&events);
    let resumed = position(&kinds, "run_resumed", 0);
    let interrupted = kinds
        .iter()
        .filter(|kind| **kind == "attempt_interrupted")
        .count();
    assert_eq!(
        interrupted, 2,
        "{tag}: alpha and beta are settled interrupted once each, across the two processes: \
         {kinds:?}"
    );
    assert!(
        kinds[resumed + 1..] == ["run_finished"],
        "{tag}: after the resume the loop only closes: {kinds:?}"
    );
    replay_equals_live(wide);
}

const KILL_HANDOFF: &str = "wide-fixture-root";

#[test]
#[ignore = "spawned by kill_inside_closure_recovers_at_width_three"]
fn closure_kill_child_at_width_three() {
    use crate::topology::effects::{InjectionMode, SubEffectPoint};
    let dir = std::path::PathBuf::from(
        crate::util::test_ambient::env_var("UPSTROKE_TEST_KILL_DIR")
            .expect("the parent names the handoff"),
    );
    let shape = match crate::util::test_ambient::env_var("UPSTROKE_TEST_KILL_SHAPE").as_deref() {
        Ok("torn") => crate::events::log::WrittenShape::Torn,
        Ok("complete") => crate::events::log::WrittenShape::Complete,
        other => panic!("the parent names the kill shape: {other:?}"),
    };
    let mut wide = durable_halting_on_gamma("closure-kill");
    crate::workspace_manager::fixture::write_file(
        &dir.join(KILL_HANDOFF),
        wide.env.fixture.root.to_string_lossy().as_bytes(),
    );
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut scheduler = gamma_first(&runner);
    let mut hooks = HaltArming {
        inner: wide.env.hooks().with_written_kill_shape(shape),
        ..HaltArming::over(&wide, SubEffectPoint::Written, InjectionMode::Kill)
    };
    let pipelines = wide.env.pipelines();
    let _ = wide.run.run_concurrently(
        &wide.env.seams(),
        &pipelines,
        &mut hooks,
        Some(&mut scheduler),
    );
    panic!("the kill inside the closure must have taken this process");
}

fn steps_to(
    wide: &mut Wide,
    hooks: &mut CasFailing,
    wanted: impl Fn(&Progress) -> bool,
    what: &str,
) -> Progress {
    let seams = wide.env.seams();
    let progress = wide
        .run
        .step(&seams, hooks)
        .unwrap_or_else(|error| panic!("{what}: {error}"));
    assert!(wanted(&progress), "{what}: {progress:?}");
    progress
}

fn halted_by_the_last_task(tag: &str, tasks: &[WideTask]) -> Wide {
    let asking = u32::try_from(tasks.len() - 1).expect("a small plan");
    let runner = RecordingRunner::new().answering(
        crate::engine::topology::scaffold::wide_responder_asking(tasks, &[], &[asking]),
    );
    let mut wide = Wide::started_with(tag, tasks, 3, WidePlans::default(), runner);
    halting(&mut wide.env);
    wide
}

fn after_the_halt(wide: &Wide) -> Vec<&'static str> {
    let kinds = kinds_of(&wide.env.durable_events());
    kinds[position(&kinds, "question_answered", 0)..].to_vec()
}

struct DecliningOnceArmed(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl crate::interaction::AnswerSource for DecliningOnceArmed {
    fn id(&self) -> &'static str {
        "declining-once-armed"
    }

    fn resolve(&self, question: &crate::ir::Question) -> Result<crate::ir::Answer, UpstrokeError> {
        self.poll(question)
    }

    fn poll(&self, _question: &crate::ir::Question) -> Result<crate::ir::Answer, UpstrokeError> {
        Ok(if self.0.load(std::sync::atomic::Ordering::SeqCst) {
            crate::ir::Answer::Declined
        } else {
            crate::ir::Answer::Unanswered
        })
    }
}

fn four() -> [WideTask; 4] {
    [
        WideTask::independent("alpha"),
        WideTask::independent("beta"),
        WideTask::independent("gamma"),
        WideTask::independent("delta"),
    ]
}

/// The registry entry of the first merge repair of `root`, as the next task of `run`.
fn first_repair_of(run: &TopologyRun, root: TaskKey) -> crate::topology::registry::TaskEntry {
    use crate::topology::registry::{Lineage, Origin, TaskEntry, repair_display_id};
    let registry = run.fold().registry().expect("a started run has a registry");
    let parent = registry.get(root).expect("the root is registered");
    TaskEntry {
        key: TaskKey(u32::try_from(registry.len()).expect("a small registry")),
        display_id: crate::ir::TaskId::from(repair_display_id(1, &parent.display_id).as_str()),
        origin: Origin::MergeRepair,
        deps: Vec::new(),
        display_deps: Vec::new(),
        lineage: Some(Lineage {
            root,
            parent: root,
            index: 1,
        }),
        ..parent.clone()
    }
}

/// The question of [`repair_awaiting_codex`]. It sorts before the one of [`sibling_parked_on`].
const AGENT_CHOICE: &str = "agent-choice";

/// The `task_spawned` of a merge repair of `root` that waits for a person to name its agent and
/// offers Codex alone.
///
/// It is planted because no rejection in the scaffold gives it: the scaffold's tasks keep a rung
/// at the floor of a repair, so a repair of theirs is runnable, and its run probed no Codex.
fn repair_awaiting_codex(run: &TopologyRun, root: TaskKey) -> TopologyEventBody {
    use crate::topology::events::{FrozenQuestion, FrozenSpawn, SpawnAdmission, TaskSpawned};
    use crate::topology::registry::{Admission, FrozenLadder};
    let mut entry = first_repair_of(run, root);
    let key = entry.key;
    let options = vec![crate::agent::codex::ADAPTER_ID.to_owned()];
    entry.ladder = FrozenLadder {
        tiers: Vec::new(),
        rungs: Vec::new(),
        floor: Some(crate::ir::Tier::Mid),
        ceiling: None,
        admission: Admission::HumanBinding {
            options: options.clone(),
        },
        ..entry.ladder
    };
    TopologyEventBody::TaskSpawned {
        data: Box::new(TaskSpawned {
            spawn: FrozenSpawn {
                key,
                entry,
                admission: SpawnAdmission::HumanBinding {
                    options: options.clone(),
                    question: FrozenQuestion {
                        id: crate::ir::QuestionId(AGENT_CHOICE.to_owned()),
                        key,
                        kind: crate::ir::QuestionKind::Unblock,
                        context: "no rung of the repair is left; name its agent".to_owned(),
                        options,
                    },
                },
            },
        }),
    }
}

fn sibling_parked_on(
    run: &TopologyRun,
    root: TaskKey,
    source: CandidateRef,
) -> Vec<TopologyEventBody> {
    use crate::topology::events::{
        AttemptFinished4, AttemptSettlement, AttemptStarted4, FrozenQuestion, FrozenSpawn,
        LeaseDisposition, LeaseGrant, SettlementTransition, SpawnAdmission, TaskDispatched,
        TaskSpawned,
    };
    let entry = first_repair_of(run, root);
    let key = entry.key;
    let binding = run
        .fold()
        .rung_binding(root, 0)
        .expect("the root's first rung");
    vec![
        TopologyEventBody::TaskSpawned {
            data: Box::new(TaskSpawned {
                spawn: FrozenSpawn {
                    key,
                    entry,
                    admission: SpawnAdmission::Runnable,
                },
            }),
        },
        TopologyEventBody::TaskDispatched {
            data: TaskDispatched {
                key,
                generation: GenerationId(0),
                base_sha: source.commit_sha.clone(),
                worktree_path: format!("tasks/k{}-g0", key.0),
                lease: LeaseGrant::InheritedLineage { root },
                source_candidate: Some(source),
            },
        },
        TopologyEventBody::AttemptStarted {
            data: AttemptStarted4 {
                key,
                generation: GenerationId(0),
                attempt: AttemptNumber(1),
                rung: 0,
                binding,
                pool: None,
                resume_session: None,
                materialization_observed: Some(crate::topology::events::Materialization::Clean),
            },
        },
        TopologyEventBody::AttemptFinished {
            data: Box::new(AttemptFinished4 {
                key,
                generation: GenerationId(0),
                attempt: AttemptNumber(1),
                record: Box::new(crate::events::AttemptRecord {
                    attempt: 1,
                    tier: "mid".to_owned(),
                    model: "scaffold-model".to_owned(),
                    pool: None,
                    resumed: false,
                    duration: Duration::from_millis(5),
                    cost_usd: Some(0.0),
                    reviews: Vec::new(),
                    session_id: None,
                    usage: None,
                    failure: Some(crate::events::FailureRecord {
                        kind: crate::ladder::FailureKind::NeedsHuman,
                        origin: crate::ladder::FailureOrigin::Worker,
                        reason: "the sibling asks which of two formats to keep".to_owned(),
                        detail: None,
                    }),
                }),
                settlement: AttemptSettlement::Closed {
                    transition: SettlementTransition::Parked {
                        question: FrozenQuestion {
                            id: crate::ir::QuestionId("sibling".to_owned()),
                            key,
                            kind: crate::ir::QuestionKind::Clarify,
                            context: "the sibling asks which of two formats to keep".to_owned(),
                            options: vec!["keep the first".to_owned()],
                        },
                    },
                    lease: LeaseDisposition::LineageHeld,
                },
            }),
        },
    ]
}

fn bounded(what: &str, body: impl FnOnce() + Send + 'static) {
    let name = std::thread::current()
        .name()
        .unwrap_or("coordinator-bounded")
        .to_owned();
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name(name)
        .spawn(move || {
            body();
            let _ = done.send(());
        })
        .expect("a thread for the bounded scenario");
    match finished.recv_timeout(BOUND) {
        Ok(()) => {}
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => panic!(
            "{what} did not end within {BOUND:?}: the coordinator waited on its inbox for a \
             pipeline that was itself waiting on the coordinator"
        ),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            panic!("{what} failed; its own panic is reported above")
        }
    }
}

#[test]
#[ignore = "spawned by a_kill_at_the_declines_synced_append_resumes_into_the_interrupted_terminal"]
fn cancelled_verification_kill_child() {
    run_cancelled_verification_kill_child();
}

#[test]
#[ignore = "spawned by the two-process container tests"]
fn container_coordinator_child() {
    let parent = crate::engine::topology::scaffold::ParentSide::attach();
    match child_env("UPSTROKE_TEST_CHILD_ROLE").as_str() {
        "fresh" => fresh_child(&parent),
        "resume" => resume_child(&parent),
        "census" => census_child(&parent),
        "owner" => owner_child(&parent),
        #[cfg(unix)]
        "hosted" => hosted_child(&parent),
        #[cfg(unix)]
        "stranded" => reaper::stranded_child(&parent),
        other => panic!("no child role `{other}`"),
    }
}

#[test]
#[ignore = "subprocess helper"]
fn hosted_linked_registry_child() {
    run_hosted_linked_registry_child();
}

/// The Windows stand-in's body: what `F_HOSTED_AGENT` and `F_HOSTED_GATE`
/// do, for the role and task its shim set. A topology module's test writes
/// and spawns nothing itself, so each step goes through the fixture.
/// - **Every role** logs its role and its directory, canonical as `pwd -P`
///   gives it, one line in the shared log.
/// - **A worker** writes `src/<task>/work.txt`, except alpha's first
///   attempt, which leaves its slot as it was.
/// - **A reviewer** writes no output. The script prints the verdict, but
///   the run's adapters answer a review with their own verdict and read no
///   output, so neither changes what the run sees.
/// - **The gate** requires its Git's common directory to be the run's, and
///   `HEAD^{tree}` to be readable. A failed requirement fails this child, so
///   the shim exits nonzero, as the script does.
#[cfg(windows)]
#[test]
#[ignore = "subprocess helper"]
fn hosted_linked_registry_role_child() {
    run_hosted_linked_registry_role_child();
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn hosted_no_request_outage_child() {
    f_hosted_no_request_child(FNoRequest::Outage);
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn hosted_no_request_damaged_child() {
    f_hosted_no_request_child(FNoRequest::Damaged);
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn hosted_no_request_opaque_child() {
    f_hosted_no_request_child(FNoRequest::Opaque);
}

#[test]
#[ignore = "spawned by the charged record's kill tests"]
fn charged_record_kill_child() {
    run_charged_record_kill_child();
}

#[cfg(unix)]
const BOUNDARY_ROOT: &str = "UPSTROKE_TEST_R5_BOUNDARY_ROOT";

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn relative_name_derive_boundary_child() {
    let Some(root) =
        crate::util::test_ambient::env_var_os(BOUNDARY_ROOT).map(std::path::PathBuf::from)
    else {
        return;
    };
    let refused = crate::workspace_manager::WorkspaceManager::derive(
        &root.join("repo"),
        &root.join("private"),
        crate::workspace_manager::fixture::RUN_ID,
        "inc-2",
    )
    .expect_err("`derive` with the resume's arguments refuses the relative value");
    let message = refused.to_string();
    assert!(
        message.contains("the inherited `GIT_OBJECT_DIRECTORY` is `../objects`")
            && message.contains("export `GIT_OBJECT_DIRECTORY` as an absolute path"),
        "{message}"
    );
}
