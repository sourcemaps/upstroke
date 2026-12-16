mod invocations;
mod reservations;
mod slots;

use crate::error::UpstrokeError;
use crate::runner::invocation::{AttemptRole, SequenceRole};
use crate::runner::{AgentId, InvocationId, ProbeTarget};
use crate::topology::events::{AttemptNumber, GenerationId, SequenceId};
use crate::topology::registry::TaskKey;

pub use self::invocations::{Admission, InvocationEnd, InvocationLedger};
pub use self::reservations::{ReservationKind, Reservations};
#[cfg_attr(
    not(test),
    expect(
        unused_imports,
        reason = "SlotTable is returned by InvocationLedger::slots; preserve the engine::topology::identity::SlotTable path"
    )
)]
pub use self::slots::SlotTable;
pub use self::slots::{SlotLimits, SlotPair};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AttemptIdentities {
    key: TaskKey,
    generation: GenerationId,
    attempt: AttemptNumber,
}

impl AttemptIdentities {
    #[must_use]
    pub const fn new(key: TaskKey, generation: GenerationId, attempt: AttemptNumber) -> Self {
        Self {
            key,
            generation,
            attempt,
        }
    }

    #[must_use]
    pub const fn worker(&self) -> InvocationId {
        InvocationId::attempt(
            self.key,
            self.generation,
            self.attempt,
            AttemptRole::Worker,
            0,
        )
    }

    #[must_use]
    pub const fn gate(&self, gate: u32, ordinal: u32) -> InvocationId {
        InvocationId::attempt(
            self.key,
            self.generation,
            self.attempt,
            AttemptRole::Gate(gate),
            ordinal,
        )
    }

    #[must_use]
    pub const fn review_pass(&self, pass: u32, ordinal: u32) -> InvocationId {
        InvocationId::attempt(
            self.key,
            self.generation,
            self.attempt,
            AttemptRole::ReviewPass(pass),
            ordinal,
        )
    }

    #[must_use]
    pub const fn review_reask(&self, reask: u32, ordinal: u32) -> InvocationId {
        InvocationId::attempt(
            self.key,
            self.generation,
            self.attempt,
            AttemptRole::ReviewReask(reask),
            ordinal,
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SequenceIdentities {
    sequence: SequenceId,
}

impl SequenceIdentities {
    #[must_use]
    pub const fn new(sequence: SequenceId) -> Self {
        Self { sequence }
    }

    #[must_use]
    pub const fn gate(&self, gate: u32, ordinal: u32) -> InvocationId {
        InvocationId::sequence(self.sequence, SequenceRole::Gate(gate), ordinal)
    }

    #[must_use]
    pub const fn review_pass(&self, pass: u32, ordinal: u32) -> InvocationId {
        InvocationId::sequence(self.sequence, SequenceRole::ReviewPass(pass), ordinal)
    }

    #[must_use]
    pub const fn review_reask(&self, reask: u32, ordinal: u32) -> InvocationId {
        InvocationId::sequence(self.sequence, SequenceRole::ReviewReask(reask), ordinal)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PreflightIdentities;

impl PreflightIdentities {
    pub fn shell(ordinal: u32) -> Result<InvocationId, UpstrokeError> {
        InvocationId::probe(ProbeTarget::Shell, ordinal)
    }

    pub fn agent(agent: &str, ordinal: u32) -> Result<InvocationId, UpstrokeError> {
        InvocationId::probe(ProbeTarget::Agent(AgentId::new(agent)), ordinal)
    }

    pub const FURTHER_POOL_STRIDE: u32 = 16;

    pub fn further_pool(
        agent: &str,
        further: u32,
        ordinal: u32,
    ) -> Result<InvocationId, UpstrokeError> {
        let refused = |why: &str| UpstrokeError::Refused {
            message: format!(
                "agent `{agent}`'s probe ordinal {ordinal} under further pool {further} has no \
                 identity of its own: {why}"
            ),
        };
        if further == 0 {
            return Err(refused(
                "further pools count from 1, and the agent's first pool keeps the adapter's own \
                 identities",
            ));
        }
        if ordinal >= Self::FURTHER_POOL_STRIDE {
            return Err(refused(&format!(
                "each pool's ordinals are {} wide, and an ordinal that wide would share an \
                 identity with the next pool's",
                Self::FURTHER_POOL_STRIDE
            )));
        }
        let shifted = further
            .checked_mul(Self::FURTHER_POOL_STRIDE)
            .and_then(|base| base.checked_add(ordinal))
            .ok_or_else(|| refused("the shifted ordinal does not fit in a `u32`"))?;
        Self::agent(agent, shifted)
    }
}

#[must_use]
pub fn is_slotted(invocation: &InvocationId) -> bool {
    match invocation {
        InvocationId::Attempt { role, .. } => !matches!(role, AttemptRole::Gate(_)),
        InvocationId::Sequence { role, .. } => !matches!(role, SequenceRole::Gate(_)),
        InvocationId::Probe { target, .. } => matches!(target, ProbeTarget::Agent(_)),
    }
}

#[cfg(test)]
mod tests;
