#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeSet;
use std::path::PathBuf;

use super::super::*;
use crate::engine::topology::identity::{
    InvocationLedger, ReservationKind, Reservations, is_slotted,
};
use crate::engine::topology::select::Entitlements;
use crate::topology::effects::{EffectSiteId, HookPhase, Injection};
use crate::topology::events::{PreparedDisposition, RejectionDisposition};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Trace {
    Effect(EffectSiteId, HookPhase),
    Appended {
        kind: &'static str,
        pipeline: usize,
        merge: usize,
        converts: Option<&'static str>,
        fast: bool,
    },
}

#[derive(Clone, Default)]
pub(super) struct Traced(std::sync::Arc<std::sync::Mutex<Vec<Trace>>>);

impl Traced {
    fn push(&self, entry: Trace) {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(entry);
    }

    pub(super) fn entries(&self) -> Vec<Trace> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

#[derive(Debug, Default)]
struct Arming {
    finished: bool,
    consulted: usize,
    at: Option<usize>,
    report: Option<PathBuf>,
}

#[derive(Clone, Default)]
pub(super) struct Killer(std::sync::Arc<std::sync::Mutex<Arming>>);

impl Killer {
    pub(super) fn at(cell: usize) -> Self {
        Self(std::sync::Arc::new(std::sync::Mutex::new(Arming {
            at: Some(cell),
            ..Arming::default()
        })))
    }

    pub(super) fn reporting(self, path: PathBuf) -> Self {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .report = Some(path);
        self
    }

    fn finished(&self) {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .finished = true;
    }

    fn fires(&self, site: EffectSiteId, phase: HookPhase) -> bool {
        let mut arming = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !arming.finished {
            return false;
        }
        let cell = arming.consulted;
        arming.consulted += 1;
        if arming.at != Some(cell) {
            return false;
        }
        if let Some(path) = &arming.report {
            crate::workspace_manager::fixture::write_file(
                path,
                serde_json::to_string(&(site, phase))
                    .expect("a cell serializes")
                    .as_bytes(),
            );
        }
        true
    }
}

struct TracingEffects {
    inner: crate::workspace_manager::HarnessEffects,
    traced: Traced,
    killer: Killer,
}

impl crate::workspace_manager::EffectHooks for TracingEffects {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        self.traced.push(Trace::Effect(site, phase));
        let shared = self.inner.phase(site, phase);
        if self.killer.fires(site, phase) {
            return crate::observations::Exported::new(std::sync::Arc::clone(self.inner.harness()))
                .carried(Injection::Kill);
        }
        shared
    }

    fn durability_ledger(&self) -> crate::util::DurabilityLedger {
        self.inner.durability_ledger()
    }

    fn refusal_cause(&self) -> Option<String> {
        self.inner.refusal_cause()
    }
}

struct TracingRunDir {
    inner: crate::rundir::HarnessHooks,
    harness: std::sync::Arc<std::sync::Mutex<crate::topology::effects::HookHarness>>,
    traced: Traced,
    killer: Killer,
}

impl crate::rundir::RunDirHooks for TracingRunDir {
    fn hook(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        self.traced.push(Trace::Effect(site, phase));
        let shared = self.inner.hook(site, phase);
        if self.killer.fires(site, phase) {
            return crate::observations::Exported::new(std::sync::Arc::clone(&self.harness))
                .carried(Injection::Kill);
        }
        shared
    }

    fn durability_ledger(&self) -> crate::util::DurabilityLedger {
        self.inner.durability_ledger()
    }
}

pub(super) struct Tracing {
    effects: TracingEffects,
    rundir: TracingRunDir,
    events: crate::events::log::HarnessEventHooks,
    container: crate::runner::container::HarnessHooks,
    spawn: crate::runner::HarnessHooks,
    pub(super) traced: Traced,
    killer: Killer,
    pub(super) states: Vec<(usize, Option<RunState>)>,
    pub(super) ledgers: Vec<Brokered>,
}

impl Tracing {
    pub(super) fn over(env: &crate::engine::topology::scaffold::WideEnv, killer: Killer) -> Self {
        let harness = &env.harness;
        let traced = Traced::default();
        Self {
            effects: TracingEffects {
                inner: crate::workspace_manager::HarnessEffects::new(std::sync::Arc::clone(
                    harness,
                )),
                traced: traced.clone(),
                killer: killer.clone(),
            },
            rundir: TracingRunDir {
                inner: crate::rundir::HarnessHooks::new(std::sync::Arc::clone(harness)),
                harness: std::sync::Arc::clone(harness),
                traced: traced.clone(),
                killer: killer.clone(),
            },
            events: crate::events::log::HarnessEventHooks::new(std::sync::Arc::clone(harness)),
            container: crate::runner::container::HarnessHooks::new(std::sync::Arc::clone(harness)),
            spawn: crate::runner::HarnessHooks::new(std::sync::Arc::clone(harness)),
            traced,
            killer,
            states: Vec::new(),
            ledgers: Vec::new(),
        }
    }
}

impl TopologyHooks for Tracing {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        &mut self.effects
    }

    fn rundir(&mut self) -> &mut dyn crate::rundir::RunDirHooks {
        &mut self.rundir
    }

    fn events(&mut self) -> &mut dyn crate::events::log::EventHooks {
        &mut self.events
    }

    fn container(&mut self) -> &mut dyn crate::runner::container::ContainerHooks {
        &mut self.container
    }

    fn spawn(&mut self) -> &mut dyn crate::agent::proc::SpawnHooks {
        &mut self.spawn
    }

    fn folded(&mut self, fold: &TopologyFold, events: &[TopologyEvent]) {
        let held = Entitlements::of(fold);
        let body = events.last().map(|event| &event.body);
        let (converts, fast) = match body {
            Some(TopologyEventBody::TaskDispatched { .. }) => (Some("dispatch"), false),
            Some(TopologyEventBody::AttemptStarted { data }) if data.attempt.0 > 1 => {
                (Some("retry"), false)
            }
            Some(TopologyEventBody::MergeVerificationStarted { .. }) => {
                (Some("integration"), false)
            }
            Some(TopologyEventBody::MergePrepared { data })
                if data.disposition == PreparedDisposition::Fast =>
            {
                (Some("integration"), true)
            }
            _ => (None, false),
        };
        self.traced.push(Trace::Appended {
            kind: body.map_or("", TopologyEventBody::kind),
            pipeline: held.pipeline_held(),
            merge: held.merge_held(),
            converts,
            fast,
        });
        self.states.push((events.len(), fold.state().cloned()));
        if fold.finished().is_some() {
            self.killer.finished();
        }
    }

    fn brokered(
        &mut self,
        fold: &TopologyFold,
        events: &[TopologyEvent],
        reservations: &Reservations,
        invocations: &InvocationLedger,
    ) {
        let body = events.last().map(|event| &event.body);
        let slots = invocations.slots();
        self.ledgers.push(Brokered {
            appended: events.len(),
            kind: body.map_or("", TopologyEventBody::kind),
            converts: body.and_then(converted_by),
            held: fold
                .registry()
                .map(|registry| {
                    registry
                        .entries()
                        .iter()
                        .filter_map(|entry| {
                            reservations.held(entry.key).map(|kind| (entry.key, kind))
                        })
                        .collect()
                })
                .unwrap_or_default(),
            outstanding: reservations.outstanding(),
            taken: reservations.taken(),
            converted: reservations.converted(),
            cancelled: reservations.cancelled(),
            granted: slots.granted(),
            released: slots.released(),
            holders: slots
                .holders()
                .into_iter()
                .map(InvocationId::render)
                .collect(),
            queued: slots
                .pending()
                .into_iter()
                .map(InvocationId::render)
                .collect(),
            registered: invocations.registered(),
            pending: invocations
                .pending()
                .into_iter()
                .map(str::to_owned)
                .collect(),
            running: invocations
                .running()
                .into_iter()
                .map(str::to_owned)
                .collect(),
            completed: invocations.completed(),
            ended_cancelled: invocations.cancelled(),
        });
    }
}

pub(super) struct Brokered {
    pub(super) appended: usize,
    kind: &'static str,
    converts: Option<(TaskKey, ReservationKind)>,
    held: Vec<(TaskKey, ReservationKind)>,
    pub(super) outstanding: usize,
    taken: u32,
    converted: u32,
    cancelled: u32,
    granted: u32,
    pub(super) released: u32,
    pub(super) holders: Vec<String>,
    pub(super) queued: Vec<String>,
    registered: usize,
    pending: Vec<String>,
    running: Vec<String>,
    completed: usize,
    ended_cancelled: usize,
}

fn converted_by(body: &TopologyEventBody) -> Option<(TaskKey, ReservationKind)> {
    match body {
        TopologyEventBody::TaskDispatched { data } => Some((data.key, ReservationKind::Dispatch)),
        TopologyEventBody::AttemptStarted { data } if data.attempt.0 > 1 => {
            Some((data.key, ReservationKind::Retry))
        }
        TopologyEventBody::MergeVerificationStarted { data } => {
            Some((data.candidate.key, ReservationKind::Integration))
        }
        TopologyEventBody::MergePrepared { data }
            if data.disposition == PreparedDisposition::Fast =>
        {
            Some((data.key, ReservationKind::Integration))
        }
        TopologyEventBody::MergeRejected { data }
            if matches!(data.disposition, RejectionDisposition::Conflict { .. }) =>
        {
            Some((data.candidate.key, ReservationKind::Integration))
        }
        _ => None,
    }
}

pub(super) fn ledger_problems(ledgers: &[Brokered]) -> Vec<String> {
    let mut problems = Vec::new();
    for at in ledgers {
        let append = format!("append {} (`{}`)", at.appended, at.kind);
        let outstanding = u32::try_from(at.outstanding).expect("a small count");
        if at.taken != at.converted + at.cancelled + outstanding {
            problems.push(format!(
                "{append}: R13 took {} reservation(s), not {} converted + {} cancelled + \
                 {outstanding} outstanding",
                at.taken, at.converted, at.cancelled
            ));
        }
        let converts: Vec<(TaskKey, ReservationKind)> = at.converts.into_iter().collect();
        if at.held != converts || at.held.len() != at.outstanding {
            problems.push(format!(
                "{append}: R13 holds {:?} of {} outstanding, and the reservation this \
                 append's caller converts after it is {:?}",
                at.held, at.outstanding, at.converts
            ));
        }
        let held = u32::try_from(at.holders.len()).expect("a small count");
        if at.granted != at.released + held {
            problems.push(format!(
                "{append}: R3 granted {} pair(s), not {} released + {held} held by {:?}",
                at.granted, at.released, at.holders
            ));
        }
        let mut slotted = BTreeSet::new();
        for running in &at.running {
            match InvocationId::parse(running) {
                Ok(invocation) if is_slotted(&invocation) => {
                    slotted.insert(running.as_str());
                }
                Ok(_) => {}
                Err(error) => problems.push(format!(
                    "{append}: R4 has `{running}` running, which is not an invocation \
                     identity: {error}"
                )),
            }
        }
        let holders: BTreeSet<&str> = at.holders.iter().map(String::as_str).collect();
        if holders != slotted || holders.len() != at.holders.len() {
            problems.push(format!(
                "{append}: R3 pairs are held by {:?}, and the slotted invocations R4 has \
                 running are {slotted:?}",
                at.holders
            ));
        }
        let queued: BTreeSet<&str> = at.queued.iter().map(String::as_str).collect();
        let pending: BTreeSet<&str> = at.pending.iter().map(String::as_str).collect();
        if queued != pending || queued.len() != at.queued.len() {
            problems.push(format!(
                "{append}: R3 has {:?} waiting for a pair, and R4 has {:?} pending",
                at.queued, at.pending
            ));
        }
        let running: BTreeSet<&str> = at.running.iter().map(String::as_str).collect();
        let partitioned = at.pending.len() + at.running.len() + at.completed + at.ended_cancelled;
        if !pending.is_disjoint(&running) || at.registered != partitioned {
            problems.push(format!(
                "{append}: R4 registers {}, not {} pending + {} running + {} completed + \
                 {} cancelled",
                at.registered,
                at.pending.len(),
                at.running.len(),
                at.completed,
                at.ended_cancelled
            ));
        }
    }
    problems
}
