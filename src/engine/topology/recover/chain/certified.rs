use super::rebuilt::RunnerRebuilt;
use crate::engine::topology::preflight::{first_unsupported, registry_bindings};
use crate::engine::topology::seams::TimeSource;
use crate::error::UpstrokeError;
use crate::runner::container::resolve::RunnerPreflight;

#[derive(Debug)]
pub struct PreflightCertified {
    rebuilt: RunnerRebuilt,
    agents: Vec<String>,
}

impl PreflightCertified {
    /// Runs the pre-flight of a saved run, then checks every binding of its registry, and every
    /// one-off binding that an answer has chosen, against what the probes reported.
    ///
    /// # Errors
    ///
    /// Returns the pre-flight's refusal, or names the first binding that its agent cannot run at
    /// the time of `clock`. Neither appends an event.
    pub fn certify(
        rebuilt: RunnerRebuilt,
        preflight: &dyn RunnerPreflight,
        clock: &dyn TimeSource,
    ) -> Result<Self, UpstrokeError> {
        preflight.certify(rebuilt.policy())?;
        refuse_unsupported_bindings(&rebuilt, preflight, clock)?;
        let agents = rebuilt
            .censused()
            .barrier()
            .records()
            .locks()
            .root()
            .started()
            .probed_agents
            .clone();
        Ok(Self { rebuilt, agents })
    }

    #[must_use]
    pub fn rebuilt(&self) -> &RunnerRebuilt {
        &self.rebuilt
    }

    #[must_use]
    pub fn into_rebuilt(self) -> RunnerRebuilt {
        self.rebuilt
    }

    pub(in crate::engine::topology::recover) fn rebuilt_mut(&mut self) -> &mut RunnerRebuilt {
        &mut self.rebuilt
    }

    #[must_use]
    pub fn probed_agents(&self) -> &[String] {
        &self.agents
    }
}

/// `Ok` when the agents that `preflight` just probed can run everything the saved run binds.
fn refuse_unsupported_bindings(
    rebuilt: &RunnerRebuilt,
    preflight: &dyn RunnerPreflight,
    clock: &dyn TimeSource,
) -> Result<(), UpstrokeError> {
    let state = rebuilt.censused().barrier().fold();
    let registry = state.registry().ok_or_else(|| UpstrokeError::Refused {
        message: "the proven prefix holds no started run, so there are no recorded bindings to \
                  check"
            .to_owned(),
    })?;
    let bindings = registry_bindings(registry, |key| state.binding_override(key));
    let Some((bound, reason)) = first_unsupported(&bindings, &preflight.reported_caps(), clock)
    else {
        return Ok(());
    };
    // It says nothing of files: the barrier may have cut a torn last line off the log.
    Err(UpstrokeError::Refused {
        message: format!(
            "cannot continue this run: {bound}, and {reason}. No new work started, no events were \
             appended and recorded decisions are unchanged. Restore support in the recorded runner \
             and retry, or start a new run with supported bindings."
        ),
    })
}
