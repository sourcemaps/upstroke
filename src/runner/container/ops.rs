// Allowlist placement: the funnel section of `effects/allowlist.toml`, which
// carries this module's review clause. `effect_site_inventory.mechanism` (2).
#![allow(clippy::disallowed_methods)]
#![forbid(clippy::disallowed_types, clippy::disallowed_macros)]

use std::path::{Path, PathBuf};

use crate::error::{ProcessFate, UpstrokeError};
use crate::topology::effects::ContainerSite;

use super::diagnostics::refused;
use super::exec;
use super::hooks::{ContainerHooks, Operation, expect_site, funnel, funnel_reporting_attempt};
use super::intent::{ContainerName, IntentWritten};
use super::runtime::{
    self, ContainerRuntime, CreateSpec, CreatedContainer, RuntimeError, Settled, StopMode,
};
use super::{GitView, GitViewRequest};

pub(in crate::runner::container) fn create_container(
    hooks: &mut dyn ContainerHooks,
    site: ContainerSite,
    runtime: &dyn ContainerRuntime,
    intent: &IntentWritten,
    covered: exec::CoveredCreate<'_>,
) -> Result<CreatedContainer, UpstrokeError> {
    expect_site(site, Operation::Create)?;
    let spec = covered.spec();
    expect_intent_for(intent, &spec.name, "created")?;
    expect_mounted_volumes_present(runtime, spec)?;
    funnel(hooks, site, || runtime.create(covered).map_err(refused))
}

fn expect_mounted_volumes_present(
    runtime: &dyn ContainerRuntime,
    spec: &CreateSpec,
) -> Result<(), UpstrokeError> {
    for mount in &spec.mounts {
        let runtime::Mount::Volume { name, target, .. } = mount else {
            continue;
        };
        let present = runtime.volume_present(name).map_err(|error| {
            let refusal = UpstrokeError::Refused {
                message: format!(
                    "the container runtime could not be asked whether the credential volume \
                     `{name}` exists before creating `{}`: {error}. A named volume that \
                     `docker create` does not find is created empty by the runtime, and R20 is \
                     `operator_owned` — \"never created or pruned by a run\" \
                     (decisions.resource_accounting.rows[R20]) — so a runtime that will not \
                     answer refuses rather than risking it",
                    spec.name
                ),
            };
            match error {
                RuntimeError::Unresolved { operation, .. } => UpstrokeError::Runner {
                    invocation: format!("the container runtime's `{operation}`"),
                    fate: ProcessFate::Unresolved,
                    source: Box::new(refusal),
                },
                RuntimeError::Unreachable { .. } | RuntimeError::Failed { .. } => refusal,
            }
        })?;
        if !present {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "the credential volume `{name}`, which `{}` mounts at `{target}`, is not \
                     present in the container runtime. R20 credential volumes are \
                     `operator_owned` and `persistent_output` — \"never created or pruned by a \
                     run\" (decisions.resource_accounting.rows[R20]) — and `docker create` \
                     creates an absent named volume rather than refusing, so this invocation is \
                     refused before any container exists",
                    spec.name
                ),
            });
        }
    }
    Ok(())
}

#[derive(Debug)]
pub struct StartFailure {
    pub attempted: bool,
    pub error: UpstrokeError,
}

pub(in crate::runner::container) fn start_container(
    hooks: &mut dyn ContainerHooks,
    site: ContainerSite,
    runtime: &dyn ContainerRuntime,
    intent: &IntentWritten,
    covered: exec::CoveredStart<'_>,
) -> Result<(), StartFailure> {
    let unattempted = |error| StartFailure {
        attempted: false,
        error,
    };
    expect_site(site, Operation::Start).map_err(unattempted)?;
    expect_intent_for(intent, covered.name(), "started").map_err(unattempted)?;
    funnel_reporting_attempt(hooks, site, || runtime.start(covered).map_err(refused))
        .map_err(|(attempted, error)| StartFailure { attempted, error })
}

fn expect_intent_for(intent: &IntentWritten, name: &str, verb: &str) -> Result<(), UpstrokeError> {
    if intent.name().as_str() == name {
        return Ok(());
    }
    Err(UpstrokeError::Refused {
        message: format!(
            "`{name}` cannot be {verb} under the intent record of `{}`; every container \
             invocation writes its own synced intent in `<R>/containers` \
             (decisions.admission_and_leases.permits.crash_reconstruction) and \
             `container start without an intent is impossible by construction` \
             (expected_failures_refusals[6])",
            intent.name()
        ),
    })
}

pub fn mount_git_view(
    hooks: &mut dyn ContainerHooks,
    site: ContainerSite,
    view: &dyn GitView,
    request: &GitViewRequest,
) -> Result<PathBuf, UpstrokeError> {
    expect_site(site, Operation::MountGitView)?;
    funnel(hooks, site, || view.materialize(request))
}

pub fn stop_container(
    hooks: &mut dyn ContainerHooks,
    site: ContainerSite,
    runtime: &dyn ContainerRuntime,
    name: &ContainerName,
    mode: StopMode,
) -> Result<Settled, UpstrokeError> {
    expect_site(site, Operation::Stop)?;
    funnel(hooks, site, || {
        runtime.stop(name.as_str(), mode).map_err(refused)
    })
}

pub fn remove_container(
    hooks: &mut dyn ContainerHooks,
    site: ContainerSite,
    runtime: &dyn ContainerRuntime,
    name: &ContainerName,
) -> Result<Settled, UpstrokeError> {
    expect_site(site, Operation::Remove)?;
    funnel(hooks, site, || {
        runtime.remove(name.as_str()).map_err(refused)
    })
}

pub fn unmount_git_view(
    hooks: &mut dyn ContainerHooks,
    site: ContainerSite,
    view: &dyn GitView,
    path: &Path,
) -> Result<(), UpstrokeError> {
    expect_site(site, Operation::UnmountGitView)?;
    funnel(hooks, site, || view.discard(path))
}
