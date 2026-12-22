#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::sync::{Arc, Mutex, PoisonError};

use super::*;
use crate::agent::proc::SpawnHooks;
use crate::events::log::{EventHooks, SyncRecord, WrittenShape};
use crate::rundir::RunDirHooks;
use crate::runner::container::ContainerHooks;
use crate::topology::effects::{
    EffectSiteId, HookHarness, HookPhase, Injection, InjectionMode, SubEffectPoint,
};
use crate::util::DurabilityLedger;
use crate::workspace_manager::EffectHooks;

#[derive(Debug, Default)]
struct Armed {
    phases: Vec<(EffectSiteId, HookPhase, Injection)>,
    delayed: Vec<(EventSite, SubEffectPoint, InjectionMode, u32)>,
    torn: Option<EventSite>,
}

#[derive(Debug, Clone, Default)]
pub(in super::super) struct Faults(Arc<Mutex<Armed>>);

impl Faults {
    fn get(&self) -> std::sync::MutexGuard<'_, Armed> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(in super::super) fn arm_phase(
        &self,
        site: EffectSiteId,
        phase: HookPhase,
        injection: Injection,
    ) -> &Self {
        self.get().phases.push((site, phase, injection));
        self
    }

    pub(in super::super) fn arm_point_after(
        &self,
        site: EventSite,
        point: SubEffectPoint,
        mode: InjectionMode,
        skip: u32,
    ) -> &Self {
        self.get().delayed.push((site, point, mode, skip));
        self
    }

    fn due(&self, site: EventSite, point: SubEffectPoint, mode: InjectionMode) -> bool {
        let mut armed = self.get();
        let Some(entry) = armed
            .delayed
            .iter_mut()
            .find(|(armed_site, at, in_mode, _)| {
                *armed_site == site && *at == point && *in_mode == mode
            })
        else {
            return false;
        };
        if entry.3 == 0 {
            return true;
        }
        entry.3 -= 1;
        false
    }

    pub(in super::super) fn disarm(&self) {
        self.get().phases.clear();
    }

    pub(in super::super) fn tear_the_first_line(&self, site: EventSite) -> &Self {
        self.get().torn = Some(site);
        self
    }

    fn phase(&self, site: EffectSiteId, phase: HookPhase) -> Injection {
        self.get()
            .phases
            .iter()
            .find(|(armed, at, _)| *armed == site && *at == phase)
            .map_or(Injection::Proceed, |(_, _, injection)| *injection)
    }
}

#[derive(Debug, Clone)]
pub(in super::super) struct ArmedRunDir {
    harness: Arc<Mutex<HookHarness>>,
    faults: Faults,
    ledger: DurabilityLedger,
}

impl RunDirHooks for ArmedRunDir {
    fn hook(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        self.harness
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .hook(site, phase);
        self.faults.phase(site, phase)
    }

    fn durability_ledger(&self) -> DurabilityLedger {
        self.ledger.clone()
    }
}

#[derive(Debug, Clone)]
pub(in super::super) struct ArmedEvents {
    harness: Arc<Mutex<HookHarness>>,
    faults: Faults,
    ledger: DurabilityLedger,
    pub(in super::super) synced: Arc<Mutex<Vec<SyncRecord>>>,
}

impl EventHooks for ArmedEvents {
    fn phase(&mut self, site: EventSite, phase: HookPhase) {
        self.harness
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .hook(EffectSiteId::Event(site), phase);
    }

    fn point(&mut self, site: EventSite, point: SubEffectPoint, mode: InjectionMode) -> Injection {
        let mut harness = self.harness.lock().unwrap_or_else(PoisonError::into_inner);
        if self.faults.due(site, point, mode) {
            harness
                .arm(EffectSiteId::Event(site), point, mode)
                .expect("the site exposes this point in this mode");
        }
        let injection = harness.hook(EffectSiteId::Event(site), HookPhase::Point { point, mode });
        drop(harness);
        crate::observations::Exported::new(Arc::clone(&self.harness)).carried(injection)
    }

    fn written_kill_shape(&mut self, site: EventSite) -> WrittenShape {
        if self.faults.get().torn == Some(site) {
            WrittenShape::Torn
        } else {
            WrittenShape::Complete
        }
    }

    fn durability_ledger(&self) -> DurabilityLedger {
        self.ledger.clone()
    }

    fn synced(&mut self, record: &SyncRecord) {
        self.synced
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(record.clone());
    }
}

#[derive(Debug, Clone)]
pub(in super::super) struct ArmedContainer {
    harness: Arc<Mutex<HookHarness>>,
    faults: Faults,
}

impl ContainerHooks for ArmedContainer {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        self.harness
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .hook(site, phase);
        self.faults.phase(site, phase)
    }
}

pub(in super::super) struct TestHooks {
    rundir: ArmedRunDir,
    pub(in super::super) events: ArmedEvents,
    effects: crate::workspace_manager::HarnessEffects,
    container: ArmedContainer,
    spawn: crate::runner::HarnessHooks,
    harness: Arc<Mutex<HookHarness>>,
    faults: Faults,
}

impl TestHooks {
    pub(in super::super) fn new() -> Self {
        let harness = Arc::new(Mutex::new(HookHarness::new()));
        let faults = Faults::default();
        let ledger = DurabilityLedger::recording();
        Self {
            rundir: ArmedRunDir {
                harness: Arc::clone(&harness),
                faults: faults.clone(),
                ledger: ledger.clone(),
            },
            events: ArmedEvents {
                harness: Arc::clone(&harness),
                faults: faults.clone(),
                ledger,
                synced: Arc::new(Mutex::new(Vec::new())),
            },
            effects: crate::workspace_manager::HarnessEffects::new(Arc::clone(&harness)),
            container: ArmedContainer {
                harness: Arc::clone(&harness),
                faults: faults.clone(),
            },
            spawn: crate::runner::HarnessHooks::new(Arc::clone(&harness)),
            harness,
            faults,
        }
    }

    pub(in super::super) fn faults(&self) -> Faults {
        self.faults.clone()
    }

    pub(in super::super) fn container_double(&self) -> ArmedContainer {
        self.container.clone()
    }

    pub(in super::super) fn arm(
        &self,
        site: EventSite,
        point: SubEffectPoint,
        mode: InjectionMode,
    ) {
        self.harness
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .arm(EffectSiteId::Event(site), point, mode)
            .expect("the site exposes this point in this mode");
    }

    pub(in super::super) fn observed(&self, site: EffectSiteId, phase: HookPhase) -> bool {
        self.harness
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .observed(site, phase)
    }

    pub(in super::super) fn first_execution_order(
        &self,
        of_interest: &[EffectSiteId],
    ) -> Vec<EffectSiteId> {
        let harness = self.harness.lock().unwrap_or_else(PoisonError::into_inner);
        let mut order: Vec<EffectSiteId> = Vec::new();
        for seen in harness.coverage() {
            if seen.phase == HookPhase::Before
                && of_interest.contains(&seen.site)
                && !order.contains(&seen.site)
            {
                order.push(seen.site);
            }
        }
        order
    }
}

impl TopologyHooks for TestHooks {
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
