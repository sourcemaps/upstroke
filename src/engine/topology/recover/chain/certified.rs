use super::rebuilt::RunnerRebuilt;
use crate::error::UpstrokeError;
use crate::runner::container::resolve::RunnerPreflight;

#[derive(Debug)]
pub struct PreflightCertified {
    rebuilt: RunnerRebuilt,
    agents: Vec<String>,
}

impl PreflightCertified {
    pub fn certify(
        rebuilt: RunnerRebuilt,
        preflight: &dyn RunnerPreflight,
    ) -> Result<Self, UpstrokeError> {
        preflight.certify(rebuilt.policy())?;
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
