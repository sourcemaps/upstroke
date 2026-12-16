use std::collections::{BTreeMap, VecDeque};

use crate::error::UpstrokeError;
use crate::runner::{Cancellation, InvocationId};

use super::super::attempt::AttemptJob;
use super::protocol::{Identity, PipelineId, Reply};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Busy {
    Running,
    Awaiting,
    Invoking(InvocationId),
    Done,
}

pub(super) struct Live {
    pub(super) identity: Identity,
    pub(super) cancel: Cancellation,
    pub(super) cancelled: bool,
    pub(super) busy: Busy,
    pub(super) running: Option<InvocationId>,
    pub(super) job: Option<AttemptJob>,
}

pub(super) enum Interrupt {
    Halt,
    Shutdown,
    Failed(UpstrokeError),
}

impl Interrupt {
    pub(super) const fn describe(&self) -> &'static str {
        match self {
            Self::Halt => "a halting settlement",
            Self::Shutdown => "a shutdown",
            Self::Failed(_) => "an error that ends the command",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum VerifyEnd {
    Arrived,
    Abandoned,
    Interrupted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Origin {
    Pipeline,
    Injected,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum GateMode {
    #[default]
    Open,
    Closed,
    Verifying {
        granting: bool,
    },
}

// The snapshot gate (the record's R-W). The frozen stale integration reclaims every
// snapshot intent of the execution root, so no attempt snapshot may be live while
// `integrate()` runs outside its verification: attempt pipelines ask before each
// snapshot they add (`SnapshotBegin`) and report after removing it (`SnapshotEnd`).
// Owned by the coordinator thread alone; a grant is a reply on the asking
// pipeline's oneshot. Open grants at once; Closed queues; Verifying grants until
// the verification's completion arrives and queues after it. A pipeline that ends
// releases what it held and what it was waiting for.
#[derive(Default)]
pub(super) struct SnapshotGate {
    pub(super) held: BTreeMap<PipelineId, u32>,
    pub(super) waiting: VecDeque<(PipelineId, Reply)>,
    pub(super) mode: GateMode,
}

impl SnapshotGate {
    pub(super) fn live(&self) -> u32 {
        self.held.values().copied().fold(0, u32::saturating_add)
    }

    pub(super) const fn granting(&self) -> bool {
        matches!(
            self.mode,
            GateMode::Open | GateMode::Verifying { granting: true }
        )
    }

    pub(super) const fn closed(&self) -> bool {
        matches!(self.mode, GateMode::Closed)
    }

    pub(super) fn draining(&self) -> bool {
        self.closed() && self.live() > 0
    }

    pub(super) fn grant(&mut self, pipeline: PipelineId) {
        let held = self.held.entry(pipeline).or_insert(0);
        *held = held.saturating_add(1);
    }

    pub(super) fn end(&mut self, pipeline: PipelineId) -> bool {
        match self.held.get_mut(&pipeline) {
            Some(held) if *held > 0 => {
                *held -= 1;
                if *held == 0 {
                    self.held.remove(&pipeline);
                }
                true
            }
            _ => false,
        }
    }

    pub(super) fn release(&mut self, pipeline: PipelineId) {
        self.held.remove(&pipeline);
        self.waiting.retain(|(waiting, _)| *waiting != pipeline);
    }

    pub(super) fn take_granted(&mut self) -> Vec<(PipelineId, Reply)> {
        if !self.granting() {
            return Vec::new();
        }
        let granted: Vec<(PipelineId, Reply)> = self.waiting.drain(..).collect();
        for (pipeline, _) in &granted {
            self.grant(*pipeline);
        }
        granted
    }
}
