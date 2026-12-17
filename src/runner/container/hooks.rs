#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::sync::{Arc, Mutex};

use crate::error::UpstrokeError;
use crate::topology::effects::{ContainerSite, EffectSiteId, HookHarness, HookPhase, Injection};

use super::runtime::{ContainerTrace, TracePhase};

pub trait ContainerHooks {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection;

    fn trace(&self) -> ContainerTrace {
        ContainerTrace::off()
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct NoHooks;

impl ContainerHooks for NoHooks {
    fn phase(&mut self, _site: EffectSiteId, _phase: HookPhase) -> Injection {
        Injection::Proceed
    }
}

#[derive(Debug, Clone, Default)]
pub struct HarnessHooks {
    harness: crate::observations::Exported,
    trace: ContainerTrace,
}

impl HarnessHooks {
    #[must_use]
    pub fn new(harness: Arc<Mutex<HookHarness>>) -> Self {
        Self {
            harness: crate::observations::Exported::new(harness),
            trace: ContainerTrace::off(),
        }
    }

    #[must_use]
    pub fn harness(&self) -> &Arc<Mutex<HookHarness>> {
        self.harness.harness()
    }

    #[must_use]
    pub fn recording_trace(mut self, trace: ContainerTrace) -> Self {
        self.trace = trace;
        self
    }
}

impl ContainerHooks for HarnessHooks {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        self.harness.hook(site, phase)
    }

    fn trace(&self) -> ContainerTrace {
        self.trace.clone()
    }
}

fn apply(injection: Injection, site: EffectSiteId, phase: HookPhase) -> Result<(), UpstrokeError> {
    match injection {
        Injection::Proceed => Ok(()),
        Injection::Kill => std::process::abort(),
        Injection::Error => Err(UpstrokeError::Refused {
            message: format!("the container funnel was made to fail at `{site}` ({phase})"),
        }),
    }
}

pub(super) fn funnel<T>(
    hooks: &mut dyn ContainerHooks,
    site: ContainerSite,
    primitive: impl FnOnce() -> Result<T, UpstrokeError>,
) -> Result<T, UpstrokeError> {
    funnel_reporting_attempt(hooks, site, primitive).map_err(|(_, error)| error)
}

pub(super) fn funnel_reporting_attempt<T>(
    hooks: &mut dyn ContainerHooks,
    site: ContainerSite,
    primitive: impl FnOnce() -> Result<T, UpstrokeError>,
) -> Result<T, (bool, UpstrokeError)> {
    let id = EffectSiteId::Container(site);
    let trace = hooks.trace();
    trace.site(site, TracePhase::Before);
    if let Err(error) = apply(hooks.phase(id, HookPhase::Before), id, HookPhase::Before) {
        return Err((false, error));
    }
    let produced = primitive().map_err(|error| (true, error))?;
    if let Err(error) = apply(hooks.phase(id, HookPhase::After), id, HookPhase::After) {
        return Err((true, error));
    }
    trace.site(site, TracePhase::After);
    Ok(produced)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Operation {
    WriteIntent,
    Create,
    Start,
    MountGitView,
    Stop,
    Remove,
    UnmountGitView,
    RemoveIntent,
}

const fn operation_of(site: ContainerSite) -> Operation {
    match site {
        ContainerSite::WriteIntent => Operation::WriteIntent,
        ContainerSite::Create => Operation::Create,
        ContainerSite::Start => Operation::Start,
        ContainerSite::MountGitView => Operation::MountGitView,
        ContainerSite::Stop => Operation::Stop,
        ContainerSite::Remove => Operation::Remove,
        ContainerSite::UnmountGitView => Operation::UnmountGitView,
        ContainerSite::RemoveIntent => Operation::RemoveIntent,
    }
}

pub(super) fn expect_site(site: ContainerSite, wanted: Operation) -> Result<(), UpstrokeError> {
    if operation_of(site) == wanted {
        return Ok(());
    }
    Err(UpstrokeError::Refused {
        message: format!(
            "the container funnel was asked to perform {wanted:?} under site \
             `Container.{}`; every effectful funnel API takes its group's site by value \
             (decisions.effect_site_inventory.identity) and the site must name the \
             operation it accounts for",
            site.name()
        ),
    })
}
