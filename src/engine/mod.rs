#![deny(clippy::disallowed_methods)]
#![cfg_attr(not(test), forbid(clippy::disallowed_types))]
#![forbid(clippy::disallowed_macros)]

pub(crate) mod assembly;
mod attempt;
mod classify;
mod coordinator;
mod options;
mod preflight;
pub(crate) mod report;
mod resume;
pub(crate) mod topology;

pub use coordinator::{run, run_harness, run_with};
pub use options::{
    DEFAULT_ATTEMPT_TIMEOUT, DEFAULT_MAX_DEFERS, Harness, ResumeOptions, RunOptions,
};
pub use report::{PoolDrainRow, RunOutcome, RunReport, TaskReport, TaskRunStatus, topo_order};
pub use resume::resume;

pub use crate::agent::{AdapterSource, BuiltinAdapters};
pub use crate::events::{AttemptRecord, FailureRecord};
pub use crate::ladder::{AttemptFailure, FailureKind, FailureOrigin};

#[cfg(test)]
mod tests;

// The tests' way to the two resumes that nothing outside the crate can call. It stands below
// `mod tests;`, because an item above that would count as production code before the tests.
#[cfg(test)]
pub(crate) use resume::{resume_harness, resume_with};
