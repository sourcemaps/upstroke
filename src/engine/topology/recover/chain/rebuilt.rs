use super::censused::ResumeCensused;
use crate::config::RunnerSelection;
use crate::error::UpstrokeError;
use crate::runner::container::resolve::{InspectionRefusal, rebuild_by_inspection};
use crate::runner::container::runtime::ContainerRuntime;
use crate::topology::events::{RunnerKind, RunnerPolicy};

#[derive(Debug)]
pub struct RunnerRebuilt {
    censused: ResumeCensused,
    policy: RunnerPolicy,
    warnings: Vec<String>,
}

impl RunnerRebuilt {
    pub fn rebuild(
        censused: ResumeCensused,
        today: &RunnerSelection,
        runtime: Option<&dyn ContainerRuntime>,
    ) -> Result<Self, UpstrokeError> {
        let record = censused
            .barrier()
            .records()
            .locks()
            .root()
            .started()
            .runner
            .clone();
        let mut warnings = Vec::new();
        let policy = match record.kind {
            RunnerKind::Container => {
                let runtime = runtime.ok_or(UpstrokeError::Refused {
                    message: InspectionRefusal::RuntimeUnavailable {
                        operation: crate::runner::container::runtime::RuntimeOp::Probe,
                        detail: "this process was given no container runtime to inspect".to_owned(),
                    }
                    .to_string(),
                })?;
                rebuild_by_inspection(runtime, &record, today, &mut warnings)?
            }
            RunnerKind::Host => {
                if today.kind != RunnerKind::Host {
                    warnings.push(format!(
                        "[runner] in the config selects the `{:?}` runner and this run \
                         recorded the host runner. A run keeps the boundary and image it \
                         started with, so the recorded runner is rebuilt and the \
                         configured one is ignored.",
                        today.kind
                    ));
                }
                record.clone()
            }
        };
        Ok(Self {
            censused,
            policy,
            warnings,
        })
    }

    #[must_use]
    pub fn censused(&self) -> &ResumeCensused {
        &self.censused
    }

    #[must_use]
    pub fn into_censused(self) -> ResumeCensused {
        self.censused
    }

    pub(in crate::engine::topology::recover) fn censused_mut(&mut self) -> &mut ResumeCensused {
        &mut self.censused
    }

    #[must_use]
    pub fn policy(&self) -> &RunnerPolicy {
        &self.policy
    }

    #[must_use]
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }
}
