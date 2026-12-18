#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(in super::super) struct ArmedFinalization {
    inner: HarnessTopologyHooks,
    effects: ArmedSite,
    rundir: ArmedSite,
}

pub(in super::super) struct OrderedHooks {
    inner: HarnessTopologyHooks,
    effects: OrderedEffects,
    events: OrderedEvents,
}

type SharedTimeline = Arc<Mutex<Vec<(EffectSiteId, HookPhase)>>>;

struct OrderedEffects {
    inner: crate::workspace_manager::HarnessEffects,
    timeline: SharedTimeline,
}

struct OrderedEvents {
    inner: crate::events::log::HarnessEventHooks,
    timeline: SharedTimeline,
}

impl OrderedHooks {
    pub(in super::super) fn new(harness: &Arc<Mutex<HookHarness>>) -> Self {
        let timeline: SharedTimeline = Arc::new(Mutex::new(Vec::new()));
        Self {
            inner: HarnessTopologyHooks::new(Arc::clone(harness)),
            effects: OrderedEffects {
                inner: crate::workspace_manager::HarnessEffects::new(Arc::clone(harness)),
                timeline: Arc::clone(&timeline),
            },
            events: OrderedEvents {
                inner: crate::events::log::HarnessEventHooks::new(Arc::clone(harness)),
                timeline,
            },
        }
    }

    pub(in super::super) fn timeline(&self) -> SharedTimeline {
        Arc::clone(&self.effects.timeline)
    }
}

impl crate::workspace_manager::EffectHooks for OrderedEffects {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        self.timeline
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((site, phase));
        self.inner.phase(site, phase)
    }

    fn refusal_cause(&self) -> Option<String> {
        self.inner.refusal_cause()
    }
}

impl crate::events::log::EventHooks for OrderedEvents {
    fn phase(&mut self, site: EventSite, phase: HookPhase) {
        self.timeline
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((EffectSiteId::Event(site), phase));
        self.inner.phase(site, phase);
    }

    fn point(&mut self, site: EventSite, point: SubEffectPoint, mode: InjectionMode) -> Injection {
        self.inner.point(site, point, mode)
    }
}

impl TopologyHooks for OrderedHooks {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        &mut self.effects
    }

    fn rundir(&mut self) -> &mut dyn rundir::RunDirHooks {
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

pub(in super::super) struct ArmedSite {
    pub(in super::super) harness: Arc<Mutex<HookHarness>>,
    pub(in super::super) at: (EffectSiteId, HookPhase),
    pub(in super::super) injection: Injection,
    pub(in super::super) nth: usize,
    pub(in super::super) seen: usize,
    pub(in super::super) report: Option<PathBuf>,
}

impl ArmedSite {
    pub(in super::super) fn consult(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        self.harness
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .hook(site, phase);
        if let Some(path) = &self.report {
            report(
                path,
                &serde_json::to_string(&(site, phase)).expect("a consulted cell serializes"),
            );
        }
        if (site, phase) != self.at {
            return Injection::Proceed;
        }
        self.seen += 1;
        if self.seen == self.nth {
            self.injection
        } else {
            Injection::Proceed
        }
    }
}

impl ArmedFinalization {
    pub(in super::super) fn new(
        harness: &Arc<Mutex<HookHarness>>,
        at: (EffectSiteId, HookPhase),
    ) -> Self {
        Self::answering(harness, at, Injection::Error)
    }

    pub(super) fn answering(
        harness: &Arc<Mutex<HookHarness>>,
        at: (EffectSiteId, HookPhase),
        injection: Injection,
    ) -> Self {
        Self::answering_at_nth(harness, at, injection, 1)
    }

    pub(in super::super) fn answering_at_nth(
        harness: &Arc<Mutex<HookHarness>>,
        at: (EffectSiteId, HookPhase),
        injection: Injection,
        nth: usize,
    ) -> Self {
        let armed = || ArmedSite {
            harness: Arc::clone(harness),
            at,
            injection,
            nth,
            seen: 0,
            report: None,
        };
        Self {
            inner: HarnessTopologyHooks::new(Arc::clone(harness)),
            effects: armed(),
            rundir: armed(),
        }
    }

    pub(super) fn reporting_to(mut self, path: &Path) -> Self {
        self.effects.report = Some(path.to_path_buf());
        self.rundir.report = Some(path.to_path_buf());
        self
    }
}

impl crate::workspace_manager::EffectHooks for ArmedSite {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        self.consult(site, phase)
    }

    fn refusal_cause(&self) -> Option<String> {
        None
    }
}

impl rundir::RunDirHooks for ArmedSite {
    fn hook(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        self.consult(site, phase)
    }
}

impl TopologyHooks for ArmedFinalization {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        &mut self.effects
    }

    fn rundir(&mut self) -> &mut dyn rundir::RunDirHooks {
        &mut self.rundir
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
