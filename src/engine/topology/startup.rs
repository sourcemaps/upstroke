use std::path::{Path, PathBuf};

use crate::error::UpstrokeError;
use crate::rundir::{
    self, HuskDisposition, PrivateHalfOwnership, PrivateHalfProof, Reclaimable, RetainReason,
    RunDirClass, RunDirHooks, UnboundShape,
};
use crate::runner::container::census::{Census, CensusStart, run_startup_census};

use super::seams::TopologyHooks;

mod roots;
mod types;

use roots::{root_in_the_way, unless_its_root_is_there};
pub use types::{
    CensusInputs, FailedStep, RunDirCensusReport, RunDirEntry, RunDirOutcome, StartupCensus,
};
pub use witness::{FreshCensused, WorktreeLocked};

pub fn startup_census(
    locked: WorktreeLocked,
    hooks: &mut dyn TopologyHooks,
    inputs: &CensusInputs<'_>,
) -> Result<FreshCensused, UpstrokeError> {
    FreshCensused::establish(locked, hooks, inputs)
}

fn both_halves(
    hooks: &mut dyn TopologyHooks,
    inputs: &CensusInputs<'_>,
    start: &CensusStart,
) -> Result<StartupCensus, UpstrokeError> {
    let census = Census {
        private_root: inputs.authorized_root,
        start,
        runtime: inputs.runtime,
        liveness: inputs.liveness,
        view: inputs.view,
    };
    let containers = run_startup_census(hooks.container(), &census)?;
    let run_dirs = census_run_dirs(hooks.rundir(), inputs, start.own_run())?;
    Ok(StartupCensus {
        containers,
        run_dirs,
    })
}

pub(crate) fn census_run_dirs(
    hooks: &mut dyn RunDirHooks,
    inputs: &CensusInputs<'_>,
    own_run: Option<&str>,
) -> Result<RunDirCensusReport, UpstrokeError> {
    let scanned: Vec<Scanned> = enumerate(inputs.repo_root)?
        .iter()
        .map(|run_id| scan(run_id, inputs, own_run))
        .collect();

    let mut entries = Vec::with_capacity(scanned.len());
    for item in scanned {
        let outcome = apply(hooks, &item.public, item.plan);
        entries.push(RunDirEntry {
            run_id: item.run_id,
            public: item.public,
            locator: item.locator,
            class: item.class,
            outcome,
        });
    }
    Ok(RunDirCensusReport { entries })
}

fn enumerate(repo_root: &Path) -> Result<Vec<String>, UpstrokeError> {
    let names = rundir::run_dir_names(repo_root);
    if names.is_empty() {
        let runs = rundir::runs_root(repo_root);
        match std::fs::read_dir(&runs) {
            Ok(_) => {}
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => {}
            Err(source) => return Err(UpstrokeError::Io { path: runs, source }),
        }
    }
    Ok(names)
}

#[derive(Debug)]
struct Scanned {
    run_id: String,
    public: PathBuf,
    locator: Option<PathBuf>,
    class: RunDirClass,
    plan: Planned,
}

#[derive(Debug)]
enum Planned {
    ReclaimPublicOnly(UnboundShape),
    ReclaimBothHalves(PrivateHalfProof),
    Retain(RetainReason),
    KeepForRoot {
        root: Option<PathBuf>,
        detail: String,
    },
    RepairStaleMarker,
    Committed,
    Skip,
}

fn scan(run_id: &str, inputs: &CensusInputs<'_>, own_run: Option<&str>) -> Scanned {
    let public = rundir::public_dir(inputs.repo_root, run_id);
    let class = rundir::classify_run_dir(&public);
    scan_classified(run_id, public, class, inputs, own_run)
}

fn scan_classified(
    run_id: &str,
    public: PathBuf,
    class: RunDirClass,
    inputs: &CensusInputs<'_>,
    own_run: Option<&str>,
) -> Scanned {
    match class {
        RunDirClass::Indeterminate => Scanned {
            run_id: run_id.to_owned(),
            public,
            locator: None,
            class,
            plan: Planned::Retain(RetainReason::ClassificationIncomplete),
        },

        RunDirClass::Committed => {
            let lock_held = rundir::is_running(&public);
            let own = own_run == Some(run_id);
            let plan = if !stale_marker_present(&public) {
                Planned::Committed
            } else if lock_held && !own {
                Planned::Skip
            } else {
                Planned::RepairStaleMarker
            };
            Scanned {
                run_id: run_id.to_owned(),
                public,
                locator: None,
                class,
                plan,
            }
        }

        RunDirClass::Husk => {
            if rundir::is_running(&public) {
                return Scanned {
                    run_id: run_id.to_owned(),
                    public,
                    locator: None,
                    class,
                    plan: Planned::Skip,
                };
            }

            let report = rundir::husk_report(
                inputs.repo_root,
                run_id,
                inputs.repo_key,
                inputs.authorized_root,
            );
            let plan = match report.disposition {
                HuskDisposition::Unstarted(Reclaimable::PublicOnly(shape)) => {
                    unless_its_root_is_there(&report.public, run_id, inputs, shape, || {
                        Planned::ReclaimPublicOnly(shape)
                    })
                }
                HuskDisposition::Unstarted(Reclaimable::BothHalves) => {
                    match rundir::prove_private_half_ownership(
                        &report.public,
                        inputs.repo_key,
                        inputs.authorized_root,
                    ) {
                        PrivateHalfOwnership::Proven(proof) => {
                            match root_in_the_way(&report.public, run_id, inputs) {
                                Some((root, detail)) => Planned::KeepForRoot { root, detail },
                                None => Planned::ReclaimBothHalves(proof),
                            }
                        }
                        PrivateHalfOwnership::NothingBound(shape) => {
                            unless_its_root_is_there(&report.public, run_id, inputs, shape, || {
                                Planned::ReclaimPublicOnly(shape)
                            })
                        }
                        PrivateHalfOwnership::Retained(reason) => Planned::Retain(reason),
                    }
                }
                HuskDisposition::Retained(reason) => Planned::Retain(reason),
            };
            Scanned {
                run_id: report.run_id,
                public: report.public,
                locator: report.locator,
                class,
                plan,
            }
        }
    }
}

fn apply(hooks: &mut dyn RunDirHooks, public: &Path, plan: Planned) -> RunDirOutcome {
    match plan {
        Planned::ReclaimPublicOnly(shape) => {
            match rundir::remove_unbound_husk(public, shape, hooks) {
                Ok(()) => RunDirOutcome::ReclaimedPublicOnly(shape),
                Err(error) => unreclaimable(FailedStep::PublicHalf, &error),
            }
        }
        Planned::ReclaimBothHalves(proof) => {
            if let Err(error) = rundir::remove_private_husk(proof, hooks) {
                return unreclaimable(FailedStep::PrivateHalf, &error);
            }
            match rundir::remove_public_husk(public, hooks) {
                Ok(()) => RunDirOutcome::ReclaimedBothHalves,
                Err(error) => unreclaimable(FailedStep::PublicHalfAfterPrivate, &error),
            }
        }
        Planned::Retain(reason) => RunDirOutcome::Retained(reason),
        Planned::KeepForRoot { root, detail } => RunDirOutcome::RootRetained { root, detail },
        Planned::RepairStaleMarker => match rundir::remove_marker(public, hooks) {
            Ok(()) => RunDirOutcome::RepairedStaleMarker,
            Err(error) => unreclaimable(FailedStep::StaleMarker, &error),
        },
        Planned::Committed => RunDirOutcome::Committed,
        Planned::Skip => RunDirOutcome::Skipped,
    }
}

fn unreclaimable(step: FailedStep, error: &UpstrokeError) -> RunDirOutcome {
    RunDirOutcome::Unreclaimable {
        step,
        detail: error.to_string(),
    }
}

fn stale_marker_present(public: &Path) -> bool {
    std::fs::symlink_metadata(public.join(rundir::MARKER)).is_ok()
        || std::fs::symlink_metadata(public.join(rundir::MARKER_STAGED)).is_ok()
}

mod witness {
    pub use fresh::FreshCensused;
    pub use locked::WorktreeLocked;

    mod locked {
        use crate::rundir::WorktreeLock;

        #[derive(Debug)]
        pub struct WorktreeLocked {
            #[allow(dead_code)]
            lock: WorktreeLock,
        }

        impl WorktreeLocked {
            #[must_use]
            pub fn from(lock: WorktreeLock) -> Self {
                Self { lock }
            }

            #[must_use]
            #[allow(dead_code)]
            pub const fn lock(&self) -> &WorktreeLock {
                &self.lock
            }

            #[must_use]
            pub fn into_lock(self) -> WorktreeLock {
                self.lock
            }
        }
    }

    mod fresh {
        use super::super::{CensusInputs, StartupCensus, both_halves};
        use super::locked::WorktreeLocked;
        use crate::engine::topology::seams::TopologyHooks;
        use crate::error::UpstrokeError;
        use crate::runner::container::census::CensusStart;

        #[derive(Debug)]
        pub struct FreshCensused {
            locked: WorktreeLocked,
            census: StartupCensus,
        }

        impl FreshCensused {
            pub(in crate::engine::topology::startup) fn establish(
                locked: WorktreeLocked,
                hooks: &mut dyn TopologyHooks,
                inputs: &CensusInputs<'_>,
            ) -> Result<Self, UpstrokeError> {
                let start = CensusStart::FreshRun {
                    incarnation: inputs.incarnation.to_owned(),
                };
                let census = both_halves(hooks, inputs, &start)?;
                Ok(Self { locked, census })
            }

            #[must_use]
            pub const fn census(&self) -> &StartupCensus {
                &self.census
            }

            #[must_use]
            #[allow(dead_code)]
            pub const fn locked(&self) -> &WorktreeLocked {
                &self.locked
            }

            #[must_use]
            pub fn into_parts(self) -> (WorktreeLocked, StartupCensus) {
                (self.locked, self.census)
            }
        }
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
use roots::could_have_a_root;
