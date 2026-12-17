//! Observer seam and effect-funnel protocol for the run-directory, answer,
//! report, and lock funnels (`RunDirHooks`, `NoHooks`, `HarnessHooks`, `apply`,
//! `funnel`).

// **This child states its own lint level and inherits nothing.** A Rust lint
// level is scoped by the module tree rather than by the file, so an out-of-line
// child of `src/rundir.rs` would otherwise inherit that file's inner
// `#![allow(clippy::disallowed_methods, clippy::disallowed_types)]` silently
// (`PR6-LANEF-004`). `funnel` takes the primitive as a closure supplied by the
// effectful funnel modules and `apply` uses `std::process::abort`, which is not
// a governed primitive, so all three governed lints are forbidden here and this
// module takes no `effects/allowlist.toml` row.
#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::sync::{Arc, Mutex};

use crate::error::UpstrokeError;
use crate::topology::effects::{EffectSiteId, HookHarness, HookPhase, Injection};
use crate::util::DurabilityLedger;

/// What a run-directory or lock funnel tells whoever is watching.
///
/// `decisions.effect_site_inventory.identity`: "every effectful funnel API
/// takes its group's site by value, and the funnel itself calls `hook(Before,
/// site) -> primitive -> hook(After, site)`, so hooks exist for every site by
/// construction".
///
/// Production passes [`NoHooks`], which answers [`Injection::Proceed`] to
/// everything. A suite passes an observer that records what was reached and
/// answers with whatever it armed. [`HarnessHooks`] wires the same calls onto
/// PR3's [`HookHarness`] so the ST-07 bijection can read them.
///
/// The two phases are not decoration. `RunDirSite::sub_effects()` is empty for
/// every site in the frozen inventory, so `Before` and `After` are the only
/// coordinates a fault can be placed at — and for the publication sites they
/// are exactly the two the fault matrix names: `T-RUNSTART`'s "kill between
/// stage and rename" is a kill at `Before`, and its "a `PublishCommitRecord`
/// error after which the record is present" is an error returned at `After`,
/// which is what [`InjectionMode::ErrorReturn`](crate::topology::effects::InjectionMode)
/// means — "the funnel returns `Err` from that point **after** performing or
/// partially performing the primitive".
pub trait RunDirHooks {
    /// The funnel reached `phase` of `site`. The answer says what to do there.
    fn hook(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection;

    /// Where this observer wants the funnel's durability primitives recorded.
    ///
    /// The sibling of [`crate::workspace_manager::EffectHooks::durability_ledger`]
    /// and of `events::log::EventHooks::synced`, and for the reason
    /// `PR5-RUNDIR-057` measured: `run_creation` specifies each of the three
    /// atomic publications here as "write `<name>.tmp`, **fsync**, rename,
    /// **fsync the directory**", and with no ledger the two fsyncs were not
    /// observables at all — the whole suite stayed green with the staged file's
    /// `sync_all` deleted, because an unsynced file parses exactly like a
    /// synced one.
    ///
    /// A *handle*, taken before the funnel body runs, because `funnel` holds
    /// `&mut dyn RunDirHooks` across the body. The default records nothing.
    fn durability_ledger(&self) -> DurabilityLedger {
        DurabilityLedger::off()
    }
}

/// What production passes: nothing is armed and nothing is recorded.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoHooks;

impl RunDirHooks for NoHooks {
    fn hook(&mut self, _site: EffectSiteId, _phase: HookPhase) -> Injection {
        Injection::Proceed
    }
}

/// Wires these funnels onto PR3's [`HookHarness`], the way
/// [`crate::runner::HarnessHooks`] wires the process funnel onto it.
#[derive(Debug, Clone, Default)]
pub struct HarnessHooks {
    harness: crate::observations::Exported,
    ledger: DurabilityLedger,
}

impl HarnessHooks {
    /// Observe through `harness`.
    #[must_use]
    pub fn new(harness: Arc<Mutex<HookHarness>>) -> Self {
        Self {
            harness: crate::observations::Exported::new(harness),
            ledger: DurabilityLedger::off(),
        }
    }

    /// The harness this observer records into.
    #[must_use]
    pub fn harness(&self) -> &Arc<Mutex<HookHarness>> {
        self.harness.harness()
    }

    /// Also record every durability primitive the funnels perform.
    #[must_use]
    pub fn recording_durability(mut self) -> Self {
        self.ledger = DurabilityLedger::recording();
        self
    }

    /// The durability ledger this observer records into.
    #[must_use]
    pub fn ledger(&self) -> DurabilityLedger {
        self.ledger.clone()
    }
}

impl RunDirHooks for HarnessHooks {
    fn durability_ledger(&self) -> DurabilityLedger {
        self.ledger.clone()
    }

    fn hook(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        self.harness.hook(site, phase)
    }
}

/// Do what a hook answered.
///
/// [`Injection::Kill`] aborts rather than panicking or exiting, for the same
/// reason [`crate::agent::proc`] aborts: the claim under test is what a
/// coordinator that runs **no** cleanup leaves behind, and both of the other
/// two run some. `panic!` unwinds and runs the stack's destructors.
/// `std::process::exit` runs no stack destructors, but it is the orderly exit
/// and runs the process-exit handlers registered with the platform.
/// `std::process::abort` runs neither.
pub(super) fn apply(
    injection: Injection,
    site: EffectSiteId,
    phase: HookPhase,
) -> Result<(), UpstrokeError> {
    match injection {
        Injection::Proceed => Ok(()),
        Injection::Kill => std::process::abort(),
        Injection::Error => Err(UpstrokeError::Refused {
            message: format!("the run-directory funnel was made to fail at `{site}` ({phase})"),
        }),
    }
}

/// One effect, between its two hook phases.
///
/// An `Err` from the `After` phase is returned *after* the primitive ran, which
/// is the whole point of the error-return mode and the reason the commit
/// record's post-error helper has to stat rather than infer.
pub(super) fn funnel<T>(
    hooks: &mut dyn RunDirHooks,
    site: EffectSiteId,
    primitive: impl FnOnce() -> Result<T, UpstrokeError>,
) -> Result<T, UpstrokeError> {
    apply(hooks.hook(site, HookPhase::Before), site, HookPhase::Before)?;
    let produced = primitive()?;
    apply(hooks.hook(site, HookPhase::After), site, HookPhase::After)?;
    Ok(produced)
}
