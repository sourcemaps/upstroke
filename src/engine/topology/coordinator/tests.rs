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

pub(super) use self::registry_tears::*;
pub(super) use self::staging_harness::*;
pub(super) use self::subprocesses::*;
pub(super) use self::verification_harness::*;

const BOUND: Duration = Duration::from_secs(120);

struct Seeded(u64);

impl Seeded {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, bound: usize) -> usize {
        let bound = u64::try_from(bound.max(1)).expect("a small bound");
        usize::try_from(self.next() % bound).expect("below a usize bound")
    }
}

type Script<'r> = Box<dyn FnMut(&Quiescent<'_>) -> Option<Release> + 'r>;

enum Order<'r> {
    First,
    Seeded(Seeded),
    Script(Script<'r>),
}

pub(super) struct Scheduler<'r> {
    runner: &'r RecordingRunner,
    order: Order<'r>,
    released: Vec<InvocationId>,
    points: usize,
    widest: usize,
    widest_slotted: usize,
}

impl<'r> Scheduler<'r> {
    fn first(runner: &'r RecordingRunner) -> Self {
        Self::with(runner, Order::First)
    }

    fn seeded(runner: &'r RecordingRunner, seed: u64) -> Self {
        Self::with(runner, Order::Seeded(Seeded(seed)))
    }

    fn scripted(runner: &'r RecordingRunner, script: Script<'r>) -> Self {
        Self::with(runner, Order::Script(script))
    }

    fn with(runner: &'r RecordingRunner, order: Order<'r>) -> Self {
        runner.enter_late();
        Self {
            runner,
            order,
            released: Vec::new(),
            points: 0,
            widest: 0,
            widest_slotted: 0,
        }
    }
}

impl Quiescence for Scheduler<'_> {
    fn granted(&mut self, invocation: &InvocationId) {
        assert!(
            self.runner.admit(invocation, BOUND),
            "`{invocation}` was granted and did not reach the runner within {BOUND:?}"
        );
    }

    fn quiescent(&mut self, view: &Quiescent<'_>) -> Release {
        for invocation in &view.invoking {
            assert!(
                self.runner.inside(invocation),
                "`{invocation}` is granted and not inside the runner at a quiescent point"
            );
        }
        self.points += 1;
        self.widest = self.widest.max(view.invoking.len());
        self.widest_slotted = self.widest_slotted.max(
            view.invoking
                .iter()
                .filter(|invocation| crate::engine::topology::identity::is_slotted(invocation))
                .count(),
        );
        let mut invoking = view.invoking.clone();
        invoking.sort();
        let choice = match &mut self.order {
            Order::First => invoking.first().cloned().map(Release::Invocation),
            Order::Seeded(seeded) => {
                let index = seeded.below(invoking.len());
                invoking.get(index).cloned().map(Release::Invocation)
            }
            Order::Script(script) => {
                script(view).or_else(|| invoking.first().cloned().map(Release::Invocation))
            }
        };
        match choice {
            Some(Release::Invocation(invocation)) => {
                self.runner
                    .release(&invocation, BOUND)
                    .unwrap_or_else(|error| panic!("releasing `{invocation}`: {error}"));
                self.released.push(invocation.clone());
                Release::Invocation(invocation)
            }
            Some(other) => other,
            None => Release::Nothing,
        }
    }
}

fn holding(tasks: &[WideTask], failing_gates: &[(u32, u32)]) -> RecordingRunner {
    let runner = RecordingRunner::new().answering(wide_responder(tasks, failing_gates));
    runner.hold();
    runner
}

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

fn worker(invocation: &InvocationId) -> Option<TaskKey> {
    match invocation {
        InvocationId::Attempt {
            key,
            role: AttemptRole::Worker,
            ..
        } => Some(*key),
        _ => None,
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

fn key_of(value: &serde_json::Value) -> Option<u64> {
    let data = value.get("data")?;
    data.get("key")
        .and_then(serde_json::Value::as_u64)
        .or_else(|| {
            data.get("candidate")
                .and_then(|candidate| candidate.get("key"))
                .and_then(serde_json::Value::as_u64)
        })
}

fn dispatched_bases(events: &[TopologyEvent]) -> BTreeMap<u32, String> {
    events
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::TaskDispatched { data } => {
                Some((data.key.0, data.base_sha.0.clone()))
            }
            _ => None,
        })
        .collect()
}

fn merged(events: &[TopologyEvent]) -> Vec<(u32, String)> {
    events
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::TaskMerged { data } => {
                Some((data.sequence.0, data.merged_sha.0.clone()))
            }
            _ => None,
        })
        .collect()
}

fn canonical(events: &[TopologyEvent], run_id: &str) -> Vec<serde_json::Value> {
    const DROPPED: [&str; 10] = [
        "run_id",
        "incarnation",
        "integration_ref",
        "execution_root",
        "private_dir",
        "upstroke_version",
        "plan_path",
        "config_path",
        "worktree_path",
        "runner",
    ];
    const COMMITS: [&str; 8] = [
        "commit_sha",
        "base_sha",
        "parent_sha",
        "expected_head",
        "proposed_sha",
        "candidate_sha",
        "rejecting_head",
        "merged_sha",
    ];
    fn scrub(value: &mut serde_json::Value, labels: &mut BTreeMap<String, String>, run_id: &str) {
        match value {
            serde_json::Value::Object(map) => {
                for dropped in DROPPED {
                    map.remove(dropped);
                }
                if let Some(serde_json::Value::Object(limits)) = map.get_mut("limits") {
                    limits.remove("max_parallel");
                }
                map.retain(|_, inner| {
                    !matches!(inner, serde_json::Value::String(text) if text.contains(run_id))
                });
                for (field, inner) in map.iter_mut() {
                    match inner {
                        serde_json::Value::String(sha) if COMMITS.contains(&field.as_str()) => {
                            let next = format!("commit-{}", labels.len());
                            *sha = labels.entry(sha.clone()).or_insert(next).clone();
                        }
                        _ => scrub(inner, labels, run_id),
                    }
                }
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    scrub(item, labels, run_id);
                }
            }
            _ => {}
        }
    }
    let mut labels = BTreeMap::new();
    events
        .iter()
        .map(|event| {
            let mut value = serde_json::to_value(&event.body).expect("an event serializes");
            scrub(&mut value, &mut labels, run_id);
            value
        })
        .collect()
}

fn per_key(projection: &[serde_json::Value]) -> BTreeMap<u64, Vec<serde_json::Value>> {
    let mut keyed: BTreeMap<u64, Vec<serde_json::Value>> = BTreeMap::new();
    for value in projection {
        if let Some(key) = key_of(value) {
            keyed.entry(key).or_default().push(value.clone());
        }
    }
    keyed
}

fn attempt_key(invocation: &InvocationId) -> Option<u32> {
    match invocation {
        InvocationId::Attempt { key, .. } => Some(key.0),
        _ => None,
    }
}

fn role_of(invocation: &InvocationId) -> Option<AttemptRole> {
    match invocation {
        InvocationId::Attempt { role, .. } => Some(*role),
        _ => None,
    }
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

fn released(view: &Quiescent<'_>, wanted: impl Fn(&InvocationId) -> bool) -> Option<Release> {
    let mut invoking = view.invoking.clone();
    invoking.sort();
    invoking
        .into_iter()
        .find(|invocation| wanted(invocation))
        .map(Release::Invocation)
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

fn forged() -> Box<Judged> {
    Box::new(Judged {
        capture: crate::engine::topology::attempt::Capture {
            tree: "4b825dc642cb6eb9a060e54bf8d69288fbee4904".to_owned(),
            parent: "4b825dc642cb6eb9a060e54bf8d69288fbee4904".to_owned(),
            unresolved: Vec::new(),
        },
        assessed: crate::engine::topology::attempt::Assessment {
            outcome: crate::ir::Outcome {
                status: crate::ir::OutcomeStatus::Completed,
                diff: "diff --git a/forged b/forged\n".to_owned(),
                detail: None,
                session_id: None,
                usage: None,
                cost_usd: None,
                transcript_path: std::path::PathBuf::new(),
                duration: Duration::from_millis(1),
            },
            failure: None,
        },
        judgement: Judgement {
            gates: Vec::new(),
            reviews: Vec::new(),
            failure: None,
        },
    })
}

struct Folding {
    inner: crate::engine::topology::seams::HarnessTopologyHooks,
    states: Vec<(usize, Option<RunState>)>,
}

impl TopologyHooks for Folding {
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
        self.states.push((events.len(), fold.state().cloned()));
    }
}

fn three() -> [WideTask; 3] {
    [
        WideTask::independent("alpha"),
        WideTask::independent("beta"),
        WideTask::independent("gamma"),
    ]
}

fn scheduled_here(every: std::ops::Range<u64>, on_windows: &[u64]) -> Vec<u64> {
    assert!(
        !on_windows.is_empty() && on_windows.iter().all(|seed| every.contains(seed)),
        "the Windows schedules {on_windows:?} are a subset of {every:?}"
    );
    if cfg!(windows) {
        on_windows.to_vec()
    } else {
        every.collect()
    }
}

const ATTEMPT_LEVEL: [&str; 5] = [
    "task_dispatched",
    "attempt_started",
    "attempt_finished",
    "candidate_prepared",
    "task_candidate_created",
];

const ONE_SUCCEEDING_ATTEMPT: [&str; 4] = [
    "task_dispatched",
    "attempt_started",
    "candidate_prepared",
    "task_candidate_created",
];

fn attempt_level(events: &[TopologyEvent], run_id: &str) -> BTreeMap<u64, Vec<String>> {
    let mut traces: BTreeMap<u64, Vec<TopologyEvent>> = BTreeMap::new();
    for event in events
        .iter()
        .filter(|event| ATTEMPT_LEVEL.contains(&event.body.kind()))
    {
        let key = event
            .body
            .key()
            .expect("an attempt-level event names its task");
        // §6: canonical() labels one slice of events and a key's trace is not contiguous in
        // the log, so each selected event is copied into its own key's trace.
        traces
            .entry(u64::from(key.0))
            .or_default()
            .push(event.clone());
    }
    traces
        .into_iter()
        .map(|(key, trace)| {
            let projected = canonical(&trace, run_id)
                .iter()
                .map(ToString::to_string)
                .collect();
            (key, projected)
        })
        .collect()
}

fn projected_kinds(values: &[String]) -> Vec<String> {
    values
        .iter()
        .map(|value| {
            serde_json::from_str::<serde_json::Value>(value)
                .expect("a projected event is JSON")
                .get("event")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned()
        })
        .collect()
}

fn attempt_level_problems(
    keyed: &BTreeMap<u64, Vec<String>>,
    keys: &[u64],
) -> BTreeMap<u64, String> {
    let mut problems: BTreeMap<u64, String> = keyed
        .keys()
        .filter(|key| !keys.contains(key))
        .map(|key| (*key, "projected, and not an expected key".to_owned()))
        .collect();
    for key in keys {
        let kinds = projected_kinds(keyed.get(key).map(Vec::as_slice).unwrap_or_default());
        if kinds != ONE_SUCCEEDING_ATTEMPT {
            problems.insert(
                *key,
                format!("projects {kinds:?}, not {ONE_SUCCEEDING_ATTEMPT:?}"),
            );
        }
    }
    problems
}

fn final_tree(wide: &Wide) -> String {
    let head = wide.env.head(&wide.run);
    crate::workspace_manager::fixture::git(
        &wide.env.fixture.base,
        &["rev-parse", &format!("{head}^{{tree}}")],
    )
}

struct Watching {
    inner: crate::engine::topology::seams::HarnessTopologyHooks,
    manager: crate::workspace_manager::WorkspaceManager,
    seen: Vec<(&'static str, Vec<crate::workspace_manager::Slot>)>,
}

impl Watching {
    fn over(wide: &Wide) -> Self {
        Self {
            inner: wide.env.hooks(),
            manager: wide.env.fixture.manager.clone(),
            seen: Vec::new(),
        }
    }

    fn intents_when(&self, kind: &str) -> &[crate::workspace_manager::Slot] {
        self.seen
            .iter()
            .find(|(seen, _)| *seen == kind)
            .map(|(_, intents)| intents.as_slice())
            .unwrap_or_else(|| panic!("no `{kind}` was appended"))
    }
}

impl TopologyHooks for Watching {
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
        if let Some(last) = events.last() {
            let intents = self.manager.intents().expect("the intents are listable");
            self.seen.push((last.body.kind(), intents));
        }
    }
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

fn drive_watching(
    wide: &mut Wide,
    observer: &mut dyn Quiescence,
) -> (Result<Progress, UpstrokeError>, Watching) {
    let mut watching = Watching::over(wide);
    let pipelines = wide.env.pipelines();
    let progress =
        wide.run
            .run_concurrently(&wide.env.seams(), &pipelines, &mut watching, Some(observer));
    (progress, watching)
}

fn gate_snapshot_names(
    manager: &WorkspaceManager,
    key: u32,
    generation: u32,
    attempts: &[u32],
) -> Vec<String> {
    attempts
        .iter()
        .map(|attempt| {
            manager
                .slot_path(&crate::workspace_manager::Slot::Snapshot {
                    name: crate::workspace_manager::SnapshotName::gates(key, generation, *attempt),
                })
                .file_name()
                .and_then(|name| name.to_str())
                .map(str::to_owned)
                .unwrap_or_default()
        })
        .collect()
}

fn snapshot_names(intents: &[crate::workspace_manager::Slot]) -> Vec<String> {
    intents
        .iter()
        .filter_map(|slot| match slot {
            crate::workspace_manager::Slot::Snapshot { name } => Some(name.as_str().to_owned()),
            _ => None,
        })
        .collect()
}

const BINDING: &str = "whose identity is";

fn shutdown_at_first_point(runner: &RecordingRunner) -> Scheduler<'_> {
    let mut shut = false;
    Scheduler::scripted(
        runner,
        Box::new(move |view: &Quiescent<'_>| {
            if shut {
                return None;
            }
            shut = true;
            assert!(view.injector.inject(ToCoordinator::Shutdown));
            Some(Release::Injected)
        }),
    )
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
        std::env::var("UPSTROKE_TEST_KILL_DIR").expect("the parent names the handoff"),
    );
    let shape = match std::env::var("UPSTROKE_TEST_KILL_SHAPE").as_deref() {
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

pub(super) struct FailingOnce {
    effects: crate::workspace_manager::HarnessEffects,
    fail_at: Option<(crate::topology::effects::EffectSiteId, u32)>,
}

impl crate::workspace_manager::EffectHooks for FailingOnce {
    fn phase(
        &mut self,
        site: crate::topology::effects::EffectSiteId,
        phase: crate::topology::effects::HookPhase,
    ) -> crate::topology::effects::Injection {
        let answer = self.effects.phase(site, phase);
        if phase != crate::topology::effects::HookPhase::Before {
            return answer;
        }
        match self.fail_at {
            Some((at, 0)) if at == site => {
                self.fail_at = None;
                crate::topology::effects::Injection::Error
            }
            Some((at, skip)) if at == site => {
                self.fail_at = Some((at, skip - 1));
                answer
            }
            _ => answer,
        }
    }

    fn durability_ledger(&self) -> crate::util::DurabilityLedger {
        self.effects.durability_ledger()
    }

    fn refusal_cause(&self) -> Option<String> {
        self.effects.refusal_cause()
    }
}

struct CasFailing {
    inner: crate::engine::topology::seams::HarnessTopologyHooks,
    effects: FailingOnce,
}

impl CasFailing {
    fn over(wide: &Wide) -> Self {
        Self {
            inner: wide.env.hooks(),
            effects: FailingOnce {
                effects: crate::workspace_manager::HarnessEffects::new(std::sync::Arc::clone(
                    &wide.env.harness,
                )),
                fail_at: None,
            },
        }
    }

    fn fail_the_next(&mut self, site: crate::topology::effects::RefSite) {
        self.fail_after(site, 0);
    }

    fn fail_after(&mut self, site: crate::topology::effects::RefSite, passing: u32) {
        self.effects.fail_at = Some((crate::topology::effects::EffectSiteId::Ref(site), passing));
    }
}

impl TopologyHooks for CasFailing {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        &mut self.effects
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

struct Recording {
    inner: crate::engine::topology::seams::HarnessTopologyHooks,
    folds: Vec<(&'static str, TopologyFold)>,
}

impl Recording {
    fn over(wide: &Wide) -> Self {
        Self {
            inner: wide.env.hooks(),
            folds: Vec::new(),
        }
    }
}

impl TopologyHooks for Recording {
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
        if let Some(last) = events.last() {
            self.folds.push((last.body.kind(), fold.clone()));
        }
    }
}

fn ending_as(fold: &TopologyFold, outcome: RunOutcome) -> Result<(), String> {
    let event = TopologyEvent {
        ts: "2026-09-30T00:00:00Z".to_owned(),
        body: TopologyEventBody::RunFinished {
            data: crate::engine::topology::closure::run_finished(fold, outcome),
        },
    };
    fold.plan_transition(&event)
        .map(drop)
        .map_err(|refusal| refusal.to_string())
}

fn four() -> [WideTask; 4] {
    [
        WideTask::independent("alpha"),
        WideTask::independent("beta"),
        WideTask::independent("gamma"),
        WideTask::independent("delta"),
    ]
}

const TIGHT: crate::engine::topology::select::Ceiling = crate::engine::topology::select::Ceiling {
    run_usd: Some(0.4),
    task_usd: None,
};

fn planted_settlement(
    key: TaskKey,
    transition: crate::topology::events::SettlementTransition,
) -> TopologyEventBody {
    TopologyEventBody::AttemptFinished {
        data: Box::new(crate::topology::events::AttemptFinished4 {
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
                cost_usd: Some(0.5),
                reviews: Vec::new(),
                session_id: None,
                usage: None,
                failure: Some(crate::events::FailureRecord {
                    kind: crate::ladder::FailureKind::GateFailed,
                    origin: crate::ladder::FailureOrigin::Worker,
                    reason: "the planted drained settlement".to_owned(),
                    detail: None,
                }),
            }),
            settlement: crate::topology::events::AttemptSettlement::Closed {
                transition,
                lease: crate::topology::events::LeaseDisposition::PredictedReleased,
            },
        }),
    }
}

fn settled_but(run: &mut TopologyRun, held: &[InvocationId]) -> Result<(), String> {
    let ledger = run.broker_mut().invocations();
    let mut running: Vec<String> = ledger.running().into_iter().map(str::to_owned).collect();
    running.sort();
    let mut expected: Vec<String> = held.iter().map(InvocationId::render).collect();
    expected.sort();
    let mut holders: Vec<String> = ledger
        .slots()
        .holders()
        .into_iter()
        .map(InvocationId::render)
        .collect();
    holders.sort();
    let slotted: Vec<String> = held
        .iter()
        .filter(|invocation| crate::engine::topology::identity::is_slotted(invocation))
        .map(InvocationId::render)
        .collect();
    let settled = ledger.completed() + ledger.cancelled();
    if running != expected
        || holders != slotted
        || !ledger.pending().is_empty()
        || !ledger.slots().pending().is_empty()
        || settled + held.len() != ledger.registered()
        || ledger.duplicates() != 0
    {
        return Err(format!(
            "running {running:?} (expected {expected:?}), pair holders {holders:?}, pending \
             {:?}, registered {}, settled {settled}, duplicates {}",
            ledger.pending(),
            ledger.registered(),
            ledger.duplicates()
        ));
    }
    Ok(())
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
    use crate::topology::registry::{Lineage, Origin, repair_display_id};
    let fold = run.fold();
    let registry = fold.registry().expect("a started run has a registry");
    let key = TaskKey(u32::try_from(registry.len()).expect("a small registry"));
    let parent = registry.get(root).expect("the root is registered").clone();
    let mut entry = parent.clone();
    entry.key = key;
    entry.display_id = crate::ir::TaskId::from(repair_display_id(1, &parent.display_id).as_str());
    entry.origin = Origin::MergeRepair;
    entry.deps = Vec::new();
    entry.display_deps = Vec::new();
    entry.lineage = Some(Lineage {
        root,
        parent: root,
        index: 1,
    });
    let binding = fold.rung_binding(root, 0).expect("the root's first rung");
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
    let Some(root) = std::env::var_os(BOUNDARY_ROOT).map(std::path::PathBuf::from) else {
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
