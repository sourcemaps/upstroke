#[cfg(test)]
mod container;
#[cfg(test)]
mod recording;
#[cfg(test)]
mod run;
#[cfg(test)]
mod wide;

#[cfg_attr(
    not(unix),
    expect(unused_imports, reason = "used by Unix container tests")
)]
pub(super) use self::container::CONTAINER_IMAGE_ID;
#[expect(
    unused_imports,
    reason = "preserves original `engine::topology::scaffold::*` pub(super) re-export paths"
)]
pub(super) use self::container::{CONTAINER_IMAGE_DIGEST, CONTAINER_IMAGE_REFERENCE, Contained};
pub(super) use self::container::{
    DurableIdentity, ParentSide, REVIEWER_VOLUME, ResumingOver, Served, WORKER_VOLUME,
    container_host, container_policy, container_runner, exiting, exiting_probes,
};
pub(super) use self::recording::{
    AnsweringAdapter, Ending, GATE_DIAGNOSTIC, PASSING_VERDICT, ProbeFailure, Ran, RecordingRunner,
    Responder, ScaffoldAdapters, WORKER_QUESTION, exited,
};
pub(super) use self::run::{
    KILL_CHILD_BOUND, NoSleep, OUTCOME, RETAINED_SESSION, Run, VerifyReview, child_temporary_of,
    kill_child_and_adopt, kill_child_and_adopt_in_a_scratch_tree, kill_child_environment, kill_dir,
};
pub(super) use self::wide::{
    Certifying, SlotLimitsOf, Wide, WideEnv, WidePlans, WideTask, wide_responder,
    wide_responder_asking,
};
#[expect(
    unused_imports,
    reason = "preserves original `engine::topology::scaffold::*` pub(super) re-export paths"
)]
pub(super) use self::wide::{DURABLE_INCARNATION, wide_plan};

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Condvar, Mutex};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use crate::agent::proc::{ProcessOutput, SpawnHooks};
use crate::error::UpstrokeError;
use crate::events::log::{EventHooks, EventLog, TopologyLine, site_for};
use crate::events::{AttemptRecord, BindingSummary, ChainSummary, GateSummary, RunOutcome};
use crate::gates::ShellKind;
use crate::ir::{
    Artifact, ArtifactId, Effort, Plan, PlanSource, ResolvedEffortPolicy, Task, TaskId, TaskKind,
    Tier,
};
use crate::review::{PassBinding, ReviewPlan};
use crate::rundir::RunDirHooks;
use crate::runner::container::ContainerHooks;
use crate::runner::{
    AgentId, Cancellation, CommandSpec, ExecutionRole, InvocationId, ProbeTarget, RunFuture,
    Runner, RunnerCall, RunnerRequest,
};
use crate::topology::effects::{
    EffectSiteId, EventSite, HookHarness, HookPhase, Injection, InjectionMode, SubEffectPoint,
};
use crate::topology::events::{
    AttemptFinished4, AttemptNumber, AttemptSettlement, CommitSha, Epoch, FrozenSpawn,
    GenerationId, GitRef, IncarnationId, RunStarted4, RungBinding, RunnerContract, RunnerKind,
    RunnerPolicy, SessionId, SpawnAdmission, TaskSpawned, TopologyEvent, TopologyEventBody,
    TopologyLimits,
};
use crate::topology::fold::{FrozenInputs, GenerationClass, TaskFold, TaskState, TopologyFold};
use crate::topology::paths::{PathGrammar, PathPolicy, PathPolicyVersion, PathSet};
use crate::topology::registry::{Lineage, Origin, TaskKey, TaskRegistry, repair_display_id};
use crate::topology::schema::TOPOLOGY_SCHEMA;
use crate::util::DurabilityLedger;
use crate::workspace_manager::{
    EffectHooks, HarnessEffects, WorkspaceManager,
    fixture::{Fixture, died_by_abort, run_kill_child_within, write_file},
};

use super::attempt::{AttemptPlan, GatePlan, ReviewerPlan};
use super::dispatch::{DispatchKind, DispatchRequest, Dispatched, EventEmitter, dispatch};
use super::seams::TopologyHooks;

pub(super) const ALPHA: TaskKey = TaskKey(0);
pub(super) const BETA: TaskKey = TaskKey(1);

pub(super) const AGENT: &str = "claude-code";
pub(super) const REVIEW_AGENT: &str = "copilot";

fn probed_agents() -> Vec<String> {
    vec![AGENT.to_owned(), REVIEW_AGENT.to_owned()]
}

fn task_of(id: &str) -> Task {
    Task {
        id: TaskId::from(id),
        kind: TaskKind::Refactor,
        title: format!("{id} title"),
        body: format!("{id} body"),
        depends_on: Vec::new(),
        acceptance: vec![format!("{id} passes")],
        path_hints: vec![format!("src/{id}/")],
        suggested_tier: None,
        min_tier: None,
        artifacts_in: Vec::new(),
        artifacts_out: vec![ArtifactId::from(format!("{id}-out").as_str())],
    }
}

pub(super) fn plan() -> Plan {
    Plan {
        source: PlanSource {
            adapter: "markdown".to_owned(),
            hash: "scaffold-plan-hash".to_owned(),
        },
        tasks: vec![task_of("alpha"), task_of("beta")],
        artifacts: vec![Artifact {
            id: ArtifactId::from("alpha-out"),
            produced_by: Some(TaskId::from("alpha")),
        }],
    }
}

fn chain(task: &str) -> ChainSummary {
    let tiers = vec![Tier::Mid, Tier::Frontier];
    ChainSummary {
        task: task.to_owned(),
        attempts_per: 2,
        bindings: Some(
            tiers
                .iter()
                .map(|tier| BindingSummary {
                    tier: *tier,
                    agent: AGENT.to_owned(),
                    model: format!("{task}-{tier}-model"),
                    pinned: *tier == Tier::Frontier,
                })
                .collect(),
        ),
        tiers,
    }
}

pub(super) const NORMALIZED_DIGEST: &str =
    "sha256:1010101010101010101010101010101010101010101010101010101010101010";

fn run_started(fixture: &Fixture) -> RunStarted4 {
    run_started_of(fixture, &plan(), 1, false)
}

fn run_started_of(
    fixture: &Fixture,
    plan: &Plan,
    max_parallel: u32,
    second_opinion: bool,
) -> RunStarted4 {
    let unauthenticated = RunStarted4 {
        schema: TOPOLOGY_SCHEMA,
        upstroke_version: "0.2.0-scaffold".to_owned(),
        run_id: "01SCAFFOLD00000000000000AA".to_owned(),
        incarnation: IncarnationId("01SCAFFOLDINC0000000000000".to_owned()),
        runner: RunnerPolicy {
            kind: RunnerKind::Host,
            policy: RunnerContract::HostV1,
            image: None,
            credential_volumes: None,
            mounts: Vec::new(),
        },
        probed_agents: probed_agents(),
        shell: ShellKind::Bash,
        branch: "upstroke/run-01SCAFFOLD00000000000000AA".to_owned(),
        integration_ref: GitRef("refs/heads/upstroke/run-01SCAFFOLD00000000000000AA".to_owned()),
        base_sha: CommitSha(fixture.head.clone()),
        execution_root: fixture
            .manager
            .execution_root()
            .to_string_lossy()
            .into_owned(),
        private_dir: fixture.private.to_string_lossy().into_owned(),
        plan_path: "docs/plan.md".to_owned(),
        config_path: Some("upstroke.toml".to_owned()),
        plan_hash: plan.source.hash.clone(),
        normalized_plan_digest: NORMALIZED_DIGEST.to_owned(),
        registry_digest: String::new(),
        path_policy: PathPolicy {
            version: PathPolicyVersion::V2,
            case_fold: true,
            grammar: PathGrammar::Globset,
        },
        limits: TopologyLimits {
            max_parallel,
            max_defers: 2,
            max_merge_repairs: 3,
        },
        gates: vec!["fmt".to_owned()],
        gates_from_config: true,
        gate_cmds: vec![GateSummary {
            name: "fmt".to_owned(),
            cmd: "cargo fmt --check".to_owned(),
            timeout: Duration::from_secs(60),
            shell: ShellKind::Bash,
        }],
        interaction_mode: "never".to_owned(),
        chains: plan.tasks.iter().map(|t| chain(t.id.as_str())).collect(),
        effort_policy: ResolvedEffortPolicy {
            small: Effort::Low,
            mid: Effort::High,
            frontier: Effort::Max,
            review: Effort::Medium,
        },
        reviews: ReviewPlan {
            enabled: Some(true),
            alternative_available: Some(true),
            pass_timeout_secs: Some(900),
            primary: Some(PassBinding::new(AGENT, "opus")),
            alternative: Some(PassBinding::new(REVIEW_AGENT, "gpt")),
            second_opinion: vec![
                second_opinion.then(|| PassBinding::new(REVIEW_AGENT, "gpt"));
                plan.tasks.len()
            ],
        },
    };
    let digest = TaskRegistry::originals_with_agents(
        plan,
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

pub(super) struct FoldedEmitter {
    log: EventLog,
    fold: TopologyFold,
    hooks: Box<dyn EventHooks>,
    clock: super::seams::SystemClock,
}

impl FoldedEmitter {
    pub(super) fn fold(&self) -> &TopologyFold {
        &self.fold
    }

    pub(super) fn durable_events(&self) -> Vec<TopologyEvent> {
        let bytes = std::fs::read(self.log.path()).expect("read the log back");
        TopologyFold::parse_log(&bytes).expect("the log parses")
    }

    pub(super) fn durable_kinds(&self) -> Vec<&'static str> {
        self.durable_events()
            .iter()
            .map(|event| event.body.kind())
            .collect()
    }

    pub(super) fn task(&self, key: TaskKey) -> &TaskFold {
        self.fold.task(key).expect("the task is registered")
    }

    pub(super) fn generation_class(
        &self,
        key: TaskKey,
        generation: GenerationId,
    ) -> GenerationClass {
        self.task(key)
            .generations
            .iter()
            .find(|held| held.id == generation)
            .unwrap_or_else(|| panic!("task {key} has no generation {}", generation.0))
            .class
            .clone()
    }
}

impl EventEmitter for FoldedEmitter {
    fn emit(
        &mut self,
        body: TopologyEventBody,
        _hooks: &mut dyn super::seams::TopologyHooks,
    ) -> Result<(), crate::engine::topology::emit::EmitFailure> {
        let event = TopologyEvent {
            ts: <super::seams::SystemClock as super::seams::TimeSource>::now_rfc3339(&self.clock),
            body,
        };
        let (line, round_tripped) = TopologyLine::round_trip(&event)?;
        let delta =
            self.fold
                .plan_transition(&round_tripped)
                .map_err(|error| UpstrokeError::Refused {
                    message: format!("the fold refused `{}`: {error}", event.body.kind()),
                })?;
        let site = site_for(&round_tripped.body);
        self.log
            .append_topology_hooked(site, &line, self.hooks.as_mut())?;
        self.fold.apply_delta(delta);
        Ok(())
    }

    fn standing(&self, invocation: &InvocationId) -> super::select::Standing {
        super::select::Standing::of(&self.fold, invocation)
    }
}

#[derive(Clone, Default)]
pub(super) struct Timeline(Arc<Mutex<Vec<(EffectSiteId, HookPhase)>>>);

impl Timeline {
    fn push(&self, site: EffectSiteId, phase: HookPhase) {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((site, phase));
    }

    pub(super) fn positions(&self, site: EffectSiteId, phase: HookPhase) -> Vec<usize> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .enumerate()
            .filter(|(_, seen)| **seen == (site, phase))
            .map(|(index, _)| index)
            .collect()
    }

    pub(super) fn mark(&self) -> usize {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
    }
}

struct TimelineEvents {
    inner: crate::events::log::HarnessEventHooks,
    timeline: Timeline,
}

impl EventHooks for TimelineEvents {
    fn phase(&mut self, site: EventSite, phase: HookPhase) {
        self.timeline.push(EffectSiteId::Event(site), phase);
        self.inner.phase(site, phase);
    }

    fn point(&mut self, site: EventSite, point: SubEffectPoint, mode: InjectionMode) -> Injection {
        self.inner.point(site, point, mode)
    }
}

pub(super) struct ArmedEffects {
    inner: HarnessEffects,
    timeline: Timeline,
    armed: Vec<(EffectSiteId, HookPhase, Injection)>,
}

impl ArmedEffects {
    fn new(harness: &Arc<Mutex<HookHarness>>, timeline: &Timeline) -> Self {
        Self {
            inner: HarnessEffects::new(Arc::clone(harness)).recording_durability(),
            timeline: timeline.clone(),
            armed: Vec::new(),
        }
    }

    pub(super) fn arm(&mut self, site: EffectSiteId, phase: HookPhase, injection: Injection) {
        self.armed.push((site, phase, injection));
    }
}

impl EffectHooks for ArmedEffects {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        self.timeline.push(site, phase);
        let shared = self.inner.phase(site, phase);
        for (armed_site, armed_phase, injection) in &self.armed {
            if *armed_site == site && *armed_phase == phase {
                return crate::observations::Exported::new(Arc::clone(self.inner.harness()))
                    .carried(*injection);
            }
        }
        shared
    }

    fn durability_ledger(&self) -> DurabilityLedger {
        self.inner.durability_ledger()
    }

    fn refusal_cause(&self) -> Option<String> {
        self.inner.refusal_cause()
    }
}

pub(super) struct Hooks {
    effects: ArmedEffects,
    rundir: crate::rundir::HarnessHooks,
    events: crate::events::log::HarnessEventHooks,
    container: crate::runner::container::HarnessHooks,
    spawn: crate::runner::HarnessHooks,
}

impl Hooks {
    fn new(harness: &Arc<Mutex<HookHarness>>, timeline: &Timeline) -> Self {
        Self {
            effects: ArmedEffects::new(harness, timeline),
            rundir: crate::rundir::HarnessHooks::new(Arc::clone(harness)),
            events: crate::events::log::HarnessEventHooks::new(Arc::clone(harness)),
            container: crate::runner::container::HarnessHooks::new(Arc::clone(harness)),
            spawn: crate::runner::HarnessHooks::new(Arc::clone(harness)),
        }
    }

    pub(super) fn arm(&mut self, site: EffectSiteId, phase: HookPhase, injection: Injection) {
        self.effects.arm(site, phase, injection);
    }
}

impl super::seams::TopologyHooks for Hooks {
    fn effects(&mut self) -> &mut dyn EffectHooks {
        &mut self.effects
    }

    fn rundir(&mut self) -> &mut dyn RunDirHooks {
        &mut self.rundir
    }

    fn events(&mut self) -> &mut dyn EventHooks {
        &mut self.events
    }

    fn container(&mut self) -> &mut dyn ContainerHooks {
        &mut self.container
    }

    fn spawn(&mut self) -> &mut dyn SpawnHooks {
        &mut self.spawn
    }
}
