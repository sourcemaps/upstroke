use crate::error::UpstrokeError;
use crate::runner::InvocationId;
use crate::topology::registry::TaskKey;

use super::identity::{
    Admission, InvocationEnd, InvocationLedger, ReservationKind, Reservations, SlotLimits, SlotPair,
};
use super::select::{Entitlements, Standing};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShutDown {
    pub reservations: usize,
    pub pending: usize,
}

#[derive(Debug, Default)]
pub struct PermitBroker {
    reservations: Reservations,
    invocations: InvocationLedger,
}

impl PermitBroker {
    #[must_use]
    pub fn new(slots: SlotLimits) -> Self {
        Self {
            reservations: Reservations::new(),
            invocations: InvocationLedger::with_limits(slots),
        }
    }

    #[must_use]
    pub fn for_run(derived: &Entitlements) -> Self {
        Self::new(SlotLimits::defaulted(derived.max_parallel()))
    }

    #[must_use]
    pub fn for_pipelines(slots: SlotLimits) -> Self {
        Self {
            reservations: Reservations::new(),
            invocations: InvocationLedger::for_pipelines(slots),
        }
    }

    pub fn reserve(
        &mut self,
        derived: &Entitlements,
        key: TaskKey,
        kind: ReservationKind,
    ) -> Result<(), UpstrokeError> {
        self.reservations.reserve(key, kind, derived)
    }

    pub fn convert(&mut self, key: TaskKey, kind: ReservationKind) -> Result<(), UpstrokeError> {
        self.reservations.convert(key, kind)
    }

    pub fn cancel_reservation(
        &mut self,
        key: TaskKey,
        kind: ReservationKind,
    ) -> Result<(), UpstrokeError> {
        self.reservations.cancel(key, kind)
    }

    pub fn register(
        &mut self,
        standing: &Standing,
        invocation: &InvocationId,
        slots: Option<SlotPair>,
    ) -> Result<Admission, UpstrokeError> {
        match slots {
            None => {
                self.invocations.register(invocation)?;
                Ok(Admission::Runnable)
            }
            Some(pair) => self
                .invocations
                .register_slotted(invocation, pair, standing),
        }
    }

    pub fn complete(
        &mut self,
        invocation: &InvocationId,
    ) -> Result<Vec<InvocationId>, UpstrokeError> {
        self.invocations.complete(invocation)
    }

    pub fn cancel(
        &mut self,
        invocation: &InvocationId,
    ) -> Result<Vec<InvocationId>, UpstrokeError> {
        self.invocations.cancel(invocation)
    }

    pub fn end(
        &mut self,
        invocation: &InvocationId,
        end: &InvocationEnd,
    ) -> Result<Vec<InvocationId>, UpstrokeError> {
        self.invocations.end(invocation, end)
    }

    pub fn shut_down(&mut self) -> ShutDown {
        ShutDown {
            reservations: self.reservations.cancel_all(),
            pending: self.invocations.withdraw_pending(),
        }
    }

    #[must_use]
    pub const fn reservations(&self) -> &Reservations {
        &self.reservations
    }

    #[must_use]
    pub const fn invocations(&self) -> &InvocationLedger {
        &self.invocations
    }

    pub fn halves(&mut self) -> (&mut Reservations, &mut InvocationLedger) {
        (&mut self.reservations, &mut self.invocations)
    }

    #[must_use]
    pub fn duplicates(&self) -> u32 {
        self.reservations
            .duplicates()
            .saturating_add(self.invocations.duplicates())
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.reservations.is_empty()
            && self.invocations.registered() == 0
            && self.invocations.slots().is_empty()
    }

    #[must_use]
    pub fn balances(&self) -> bool {
        self.reservations.balances() && self.invocations.balances()
    }
}

#[cfg(test)]
mod tests;
