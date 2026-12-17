use std::path::Path;

use super::barrier::BarrierHeld;
use crate::error::UpstrokeError;
use crate::rundir::RepoKey;
use crate::runner::container::GitView;
use crate::runner::container::census::{
    Census, CensusComplete, CensusReport, CensusStart, run_startup_census,
};
use crate::runner::container::runtime::{ContainerRuntime, OwnerLiveness};
use crate::topology::events::IncarnationId;

use crate::engine::topology::seams::TopologyHooks;
use crate::engine::topology::startup::{CensusInputs, RunDirCensusReport, census_run_dirs};

pub struct CensusSeams<'a> {
    pub incarnation: &'a IncarnationId,
    pub repo_root: &'a Path,
    pub repo_key: &'a RepoKey,
    pub runtime: &'a dyn ContainerRuntime,
    pub liveness: &'a dyn OwnerLiveness,
    pub view: &'a dyn GitView,
}

#[derive(Debug)]
pub struct ResumeCensused {
    barrier: BarrierHeld,
    containers: CensusComplete,
    run_dirs: RunDirCensusReport,
}

impl ResumeCensused {
    pub fn census(
        barrier: BarrierHeld,
        seams: &CensusSeams<'_>,
        hooks: &mut dyn TopologyHooks,
    ) -> Result<Self, UpstrokeError> {
        let CensusSeams {
            incarnation,
            repo_root,
            repo_key,
            runtime,
            liveness,
            view,
        } = seams;
        let run_id = barrier.records().locks().root().run_id().to_owned();
        let private_root = barrier
            .records()
            .locks()
            .root()
            .private_root()
            .to_path_buf();

        let inputs = CensusInputs {
            repo_root,
            repo_key,
            authorized_root: &private_root,
            incarnation: incarnation.0.as_str(),
            runtime: *runtime,
            liveness: *liveness,
            view: *view,
        };

        let start = CensusStart::Resume {
            run_id: run_id.clone(),
            incarnation: incarnation.0.clone(),
            barrier: barrier.stable_prefix_barrier(),
        };
        let containers = run_startup_census(
            hooks.container(),
            &Census {
                private_root: inputs.authorized_root,
                start: &start,
                runtime: inputs.runtime,
                liveness: inputs.liveness,
                view: inputs.view,
            },
        )?;

        let run_dirs = census_run_dirs(hooks.rundir(), &inputs, Some(&run_id))?;

        Ok(Self {
            barrier,
            containers,
            run_dirs,
        })
    }

    #[must_use]
    pub fn barrier(&self) -> &BarrierHeld {
        &self.barrier
    }

    #[must_use]
    pub fn into_barrier(self) -> BarrierHeld {
        self.barrier
    }

    pub(in crate::engine::topology::recover) fn barrier_mut(&mut self) -> &mut BarrierHeld {
        &mut self.barrier
    }

    #[must_use]
    pub fn containers(&self) -> &CensusReport {
        self.containers.report()
    }

    #[must_use]
    pub const fn run_dirs(&self) -> &RunDirCensusReport {
        &self.run_dirs
    }
}
