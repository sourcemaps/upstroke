#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::path::{Path, PathBuf};

use crate::error::{ProcessFate, UpstrokeError};
use crate::runner::InvocationId;
use crate::topology::effects::ContainerSite;

use super::diagnostics::refused;
use super::hooks::ContainerHooks;
use super::intent::{ContainerIntent, ContainerName};
use super::intent_store::remove_intent;
use super::ops::{remove_container, stop_container, unmount_git_view};
use super::runtime::{ContainerRuntime, CreateSpec, Liveness, QuestionBound, Settled, StopMode};
use super::{GitView, GitViewRequest};

#[derive(Debug, Clone)]
pub struct LaunchPlan {
    pub private_root: PathBuf,
    pub name: ContainerName,
    pub invocation: InvocationId,
    pub intent: ContainerIntent,
    pub spec: CreateSpec,
    pub view: GitViewRequest,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launched {
    pub name: ContainerName,
    pub intent_path: PathBuf,
    pub view_path: PathBuf,
    pub reported_image_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerToRelease {
    Absent,
    MayBeRunning,
    ObservedExited,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CauseFate {
    Settled,
    Unresolved,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CancelResidue {
    pub messages: Vec<String>,
    pub container_gone: bool,
    pub process_unresolved: bool,
}

impl CancelResidue {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "a cancel takes the funnel's three handles, the container's identity, what the \
              launch reached, and the fate of the step it follows"
)]
pub fn cancel_reached(
    hooks: &mut dyn ContainerHooks,
    runtime: &dyn ContainerRuntime,
    view: &dyn GitView,
    private_root: &Path,
    name: &ContainerName,
    container: ContainerToRelease,
    view_path: Option<&Path>,
    cause: CauseFate,
) -> CancelResidue {
    let mut residue = Vec::new();
    let mut container_gone = container != ContainerToRelease::MayBeRunning;
    let mut process_unresolved = false;
    if container != ContainerToRelease::Absent {
        match stop_container(
            hooks,
            ContainerSite::Stop,
            runtime,
            name,
            StopMode::Graceful,
        ) {
            Ok(Settled::ProcessGone) => container_gone = true,
            Ok(Settled::RemovalInProgress) => {
                residue.push(removal_in_progress_establishes_nothing("the stop", name))
            }
            Err(error) => residue.push(format!("the container could not be stopped: {error}")),
        }
        match remove_container(hooks, ContainerSite::Remove, runtime, name) {
            Ok(Settled::ProcessGone) => container_gone = true,
            Ok(Settled::RemovalInProgress) => {
                residue.push(removal_in_progress_establishes_nothing("the removal", name))
            }
            Err(
                error @ UpstrokeError::Runner {
                    fate: ProcessFate::Unresolved,
                    ..
                },
            ) => {
                process_unresolved = true;
                residue.push(error.to_string());
            }
            Err(error) => residue.push(format!("the container could not be removed: {error}")),
        }
    }
    if process_unresolved {
        residue.push(format!(
            "the R19 Git view and the R26 intent record of `{name}` are deliberately retained: a \
             process the runtime started for it could not be established gone, so this \
             invocation's processes are unresolved, and the intent is what the next census \
             reclaims both through (decisions.resource_accounting.rows[R19].at_run_end.NoRunFinished)"
        ));
        return CancelResidue {
            messages: residue,
            container_gone: false,
            process_unresolved: true,
        };
    }
    if cause == CauseFate::Unresolved {
        residue.push(format!(
            "the R19 Git view and the R26 intent record of `{name}` are deliberately retained: \
             the step this cancel follows left a process it started unresolved, and no cleanup \
             of the container establishes that process gone, so this invocation's processes are \
             unresolved, and the intent is what the next census reclaims both through \
             (decisions.resource_accounting.rows[R19].at_run_end.NoRunFinished)"
        ));
        return CancelResidue {
            messages: residue,
            container_gone,
            process_unresolved: true,
        };
    }
    if !container_gone {
        residue.push(format!(
            "the R19 Git view and the R26 intent record of `{name}` are deliberately retained: \
             the runtime confirmed neither the stop nor the removal, so the container may still \
             be running with the view mounted, and the intent is what the next census reclaims \
             both through (decisions.resource_accounting.rows[R19].at_run_end.NoRunFinished)"
        ));
        return CancelResidue {
            messages: residue,
            container_gone,
            process_unresolved: false,
        };
    }
    let mut view_survives = false;
    if let Some(path) = view_path {
        if let Err(error) = unmount_git_view(hooks, ContainerSite::UnmountGitView, view, path) {
            residue.push(format!("the R19 Git view could not be pruned: {error}"));
            view_survives = true;
        }
    }
    if view_survives {
        residue.push(format!(
            "the R26 intent record of `{name}` is deliberately retained, because it is the only \
             thing a later census can discover that unpruned R19 view through \
             (decisions.resource_accounting.rows[R19].at_run_end.NoRunFinished)"
        ));
        return CancelResidue {
            messages: residue,
            container_gone,
            process_unresolved: false,
        };
    }
    if let Err(error) = remove_intent(hooks, ContainerSite::RemoveIntent, private_root, name) {
        residue.push(format!(
            "the R26 intent record could not be removed: {error}"
        ));
    }
    CancelResidue {
        messages: residue,
        container_gone,
        process_unresolved: false,
    }
}

fn removal_in_progress_establishes_nothing(step: &str, name: &ContainerName) -> String {
    format!(
        "{step} of `{name}` was answered with another reclaimer's removal already in progress; the \
         daemon sets that flag before it kills, so this establishes nothing about the process"
    )
}

pub fn release(
    hooks: &mut dyn ContainerHooks,
    runtime: &dyn ContainerRuntime,
    view: &dyn GitView,
    private_root: &Path,
    launched: &Launched,
) -> Result<(), UpstrokeError> {
    release_classified(
        hooks,
        runtime,
        view,
        private_root,
        launched,
        ContainerToRelease::MayBeRunning,
    )
    .map_err(|failure| failure.error)
}

#[derive(Debug)]
pub struct ReleaseFailure {
    pub container_gone: bool,
    pub error: UpstrokeError,
}

pub fn release_classified(
    hooks: &mut dyn ContainerHooks,
    runtime: &dyn ContainerRuntime,
    view: &dyn GitView,
    private_root: &Path,
    launched: &Launched,
    container: ContainerToRelease,
) -> Result<(), ReleaseFailure> {
    let residue = cancel_reached(
        hooks,
        runtime,
        view,
        private_root,
        &launched.name,
        container,
        Some(&launched.view_path),
        CauseFate::Settled,
    );
    if residue.is_empty() {
        return Ok(());
    }
    Err(ReleaseFailure {
        container_gone: residue.container_gone,
        error: UpstrokeError::Refused {
            message: format!(
                "the release of `{}` could not complete every step, so this run's R19/R26 \
                 ledgers do not balance and a census will find the residue: {}",
                launched.name,
                residue.messages.join("; ")
            ),
        },
    })
}

pub const TERMINATION_OBSERVATIONS: usize = 8;

pub fn reclaim(
    hooks: &mut dyn ContainerHooks,
    runtime: &dyn ContainerRuntime,
    view: &dyn GitView,
    private_root: &Path,
    name: &ContainerName,
    view_path: Option<&Path>,
) -> Result<(), UpstrokeError> {
    stop_container(hooks, ContainerSite::Stop, runtime, name, StopMode::Kill)?;
    observe_terminated(runtime, name)?;
    remove_container(hooks, ContainerSite::Remove, runtime, name)?;
    if let Some(path) = view_path {
        unmount_git_view(hooks, ContainerSite::UnmountGitView, view, path)?;
    }
    remove_intent(hooks, ContainerSite::RemoveIntent, private_root, name)
}

pub fn observe_terminated(
    runtime: &dyn ContainerRuntime,
    name: &ContainerName,
) -> Result<Liveness, UpstrokeError> {
    for _ in 0..TERMINATION_OBSERVATIONS {
        let state = runtime
            .observe(name.as_str(), QuestionBound::Runtime)
            .map_err(refused)?;
        if state.is_terminated() {
            return Ok(state);
        }
    }
    Err(UpstrokeError::Refused {
        message: format!(
            "`{name}` is still running after {TERMINATION_OBSERVATIONS} observations and \
             cannot be observed terminated; a dead owner's or dead incarnation's labeled \
             container that cannot be observed terminated blocks admission \
             (transaction_fault_matrix[T-CONTAINER].refusal_condition)"
        ),
    })
}
