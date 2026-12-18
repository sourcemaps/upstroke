#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;
use std::time::Duration;

use super::*;
use crate::engine::topology::reachability::{
    self, ResumeAction, classify, matches_row, rows_reached,
};
use crate::events::{
    AttemptRecord, BindingSummary, BudgetKind, ChainSummary, GateSummary, ReviewPassOutcome,
    ReviewRecord, RunOutcome,
};
use crate::gates::ShellKind;
use crate::ir::{
    Artifact, ArtifactId, Effort, Plan, PlanSource, QuestionId, QuestionKind, ResolvedEffortPolicy,
    Task, TaskId, TaskKind, Tier,
};
use crate::review::{PassBinding, ReviewPlan};
use crate::topology::effects::FaultRow;
use crate::topology::events::{
    AttemptFinished4, AttemptNumber, AttemptSettlement, AttemptStarted4, BudgetExceeded4,
    CandidateLeaseEffect, CandidatePrepared, CandidateRef, CommitSha, DeferWaitElapsed4,
    GenerationCloseReason, GenerationClosed, GenerationId, GitRef, ImageIdentity, IncarnationId,
    InfrastructureKind, LeaseDisposition, LeaseGrant, MergeLeaseRelease, MergePrepared,
    MergeVerificationStarted, MergeVerificationUnavailable, MountSourceIdentity, MountSourceKind,
    PreparedDisposition, RecordedMount, RunStarted4, RungBinding, RunnerContract, RunnerKind,
    RunnerPolicy, SequenceId, SettlementTransition, TaskCandidateCreated, TaskDispatched,
    TaskMerged, TopologyEvent, TopologyEventBody, TopologyLimits, UnavailableCause,
    UnavailableOutcome, VerificationBasis, VerificationRecord, VerificationSource,
    VerificationVerdict,
};
use crate::topology::fold::{
    AmendmentRefusal, FoldError, FrozenInputs, GenerationClass, PreparedCandidate, TaskState,
    TopologyFold, TransactionClass,
};
use crate::topology::paths::{GitPath, PathGrammar, PathPolicy, PathPolicyVersion, PathSet};
use crate::topology::registry::{TaskKey, TaskRegistry};
use crate::topology::schema::TOPOLOGY_SCHEMA;

#[cfg(test)]
mod amendments;
#[cfg(test)]
mod events;
#[cfg(test)]
mod exploration;
#[cfg(test)]
mod family;
#[cfg(test)]
mod fixtures;
#[cfg(test)]
mod invariants;
#[cfg(test)]
mod mutations;
#[cfg(test)]
mod offers;

use self::events::*;
pub(crate) use self::events::{deferred_verification_fold, deferred_verification_trace};
use self::family::*;
pub(crate) use self::fixtures::inputs;
use self::fixtures::*;
use self::offers::*;

fn production_arms() -> BTreeSet<&'static str> {
    let start = include_str!("../fold/start.rs");
    let body = start
        .split("fn check_started_run(")
        .nth(1)
        .expect("the production dispatch is defined there");
    let dispatch = body
        .split("let derived = match &event.body {")
        .nth(1)
        .expect("the dispatch matches on the event body");
    let arms: BTreeSet<&str> = dispatch
        .split("TopologyEventBody::")
        .skip(1)
        .map(|rest| {
            rest.split(|ch: char| !ch.is_ascii_alphanumeric())
                .next()
                .expect("a variant name")
        })
        .collect();
    let events = include_str!("../events.rs");
    let table = events
        .split("pub fn kind(&self) -> &'static str {")
        .nth(1)
        .and_then(|rest| {
            rest.split_once("\n    }\n")
                .or_else(|| rest.split_once("\r\n    }\r\n"))
        })
        .map(|(body, _)| body)
        .expect("the kind table");
    let kinds: BTreeMap<&str, &str> = table
        .split("Self::")
        .skip(1)
        .filter_map(|rest| {
            let variant = rest.split(|ch: char| !ch.is_ascii_alphanumeric()).next()?;
            let kind = rest.split('"').nth(1)?;
            Some((variant, kind))
        })
        .collect();
    arms.iter()
        .map(|variant| {
            *kinds
                .get(variant)
                .unwrap_or_else(|| panic!("`{variant}` has no kind in the wire table"))
        })
        .collect()
}
