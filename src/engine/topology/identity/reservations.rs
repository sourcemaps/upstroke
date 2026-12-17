use std::collections::{BTreeMap, BTreeSet};

use crate::error::UpstrokeError;
use crate::topology::registry::TaskKey;

use super::super::select::{Entitlements, MERGE_ENTITLEMENTS};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ReservationKind {
    Dispatch,
    Retry,
    Integration,
}

impl ReservationKind {
    #[must_use]
    pub const fn entitlements(self) -> u32 {
        match self {
            Self::Dispatch | Self::Retry => 1,
            Self::Integration => 2,
        }
    }

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Dispatch => "dispatch",
            Self::Retry => "retry",
            Self::Integration => "integration",
        }
    }

    #[must_use]
    pub const fn holds_merge(self) -> bool {
        matches!(self, Self::Integration)
    }
}

#[derive(Debug, Default)]
pub struct Reservations {
    held: BTreeMap<TaskKey, ReservationKind>,
    taken_ever: BTreeSet<(TaskKey, ReservationKind)>,
    peak: usize,
    taken: u32,
    converted: u32,
    cancelled: u32,
    duplicates: u32,
}

impl Reservations {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn take(&mut self, key: TaskKey, kind: ReservationKind) -> Result<(), UpstrokeError> {
        if let Some((held, held_kind)) = self.held.iter().next() {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "the {} reservation for task {held} is already held; the sequential \
                     substrate asserts at most one, and the {} reservation for task {key} \
                     would be a second",
                    held_kind.name(),
                    kind.name()
                ),
            });
        }
        self.hold(key, kind);
        Ok(())
    }

    pub fn reserve(
        &mut self,
        key: TaskKey,
        kind: ReservationKind,
        derived: &Entitlements,
    ) -> Result<(), UpstrokeError> {
        if let Some(held_kind) = self.held.get(&key) {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "task {key} already holds its {} reservation, and the {} reservation asked \
                     for it would be a second for one selected task: a provisional reservation \
                     is one per selected task or candidate",
                    held_kind.name(),
                    kind.name()
                ),
            });
        }
        if derived.poisoned() {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "the {} reservation for task {key} was asked of a poisoned fold: an append \
                     returned an error, and `permits.provisional_reservations` cancels every \
                     reservation on a poisoned fold rather than taking one",
                    kind.name()
                ),
            });
        }
        let pipeline = derived
            .pipeline_held()
            .saturating_add(self.pipeline_outstanding());
        let limit = usize::try_from(derived.max_parallel()).unwrap_or(usize::MAX);
        if pipeline >= limit {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "the {} reservation for task {key} is not reservable: the fold holds {} \
                     pipeline entitlement(s) and provisional reservations {} more, {pipeline} of \
                     max_parallel = {}. A reservation is taken only when the derived count plus \
                     the outstanding reservations permits, and is never awaited",
                    kind.name(),
                    derived.pipeline_held(),
                    self.pipeline_outstanding(),
                    derived.max_parallel()
                ),
            });
        }
        if kind.holds_merge()
            && derived
                .merge_held()
                .saturating_add(self.merge_outstanding())
                >= MERGE_ENTITLEMENTS
        {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "an integration reservation for task {key} is not reservable: the one merge \
                     entitlement is held ({} by the fold, {} by a provisional reservation), and \
                     it is never awaited",
                    derived.merge_held(),
                    self.merge_outstanding()
                ),
            });
        }
        self.hold(key, kind);
        Ok(())
    }

    fn hold(&mut self, key: TaskKey, kind: ReservationKind) {
        self.held.insert(key, kind);
        self.taken_ever.insert((key, kind));
        self.taken = self.taken.saturating_add(1);
        self.peak = self.peak.max(self.held.len());
    }

    #[must_use]
    pub const fn peak(&self) -> usize {
        self.peak
    }

    pub fn convert(&mut self, key: TaskKey, kind: ReservationKind) -> Result<(), UpstrokeError> {
        if self.settle(key, kind, "converted")? {
            self.converted = self.converted.saturating_add(1);
        }
        Ok(())
    }

    pub fn cancel(&mut self, key: TaskKey, kind: ReservationKind) -> Result<(), UpstrokeError> {
        if self.settle(key, kind, "cancelled")? {
            self.cancelled = self.cancelled.saturating_add(1);
        }
        Ok(())
    }

    pub fn cancel_all(&mut self) -> usize {
        let outstanding = self.held.len();
        self.held.clear();
        self.cancelled = self
            .cancelled
            .saturating_add(u32::try_from(outstanding).unwrap_or(u32::MAX));
        outstanding
    }

    pub fn cancel_any(&mut self) -> bool {
        self.cancel_all() > 0
    }

    fn settle(
        &mut self,
        key: TaskKey,
        kind: ReservationKind,
        verb: &str,
    ) -> Result<bool, UpstrokeError> {
        match self.held.get(&key) {
            Some(held_kind) if *held_kind == kind => {
                self.held.remove(&key);
                Ok(true)
            }
            Some(held_kind) => Err(UpstrokeError::Refused {
                message: format!(
                    "the {} reservation for task {key} was {verb}, but the one task {key} holds \
                     is its {} reservation",
                    kind.name(),
                    held_kind.name()
                ),
            }),
            None if self.taken_ever.contains(&(key, kind)) => {
                self.duplicates = self.duplicates.saturating_add(1);
                Ok(false)
            }
            None => Err(UpstrokeError::Refused {
                message: format!(
                    "the {} reservation for task {key} was {verb}, and none was ever taken for it",
                    kind.name()
                ),
            }),
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }

    #[must_use]
    pub fn held(&self, key: TaskKey) -> Option<ReservationKind> {
        self.held.get(&key).copied()
    }

    #[must_use]
    pub fn outstanding(&self) -> usize {
        self.held.len()
    }

    #[must_use]
    pub fn pipeline_outstanding(&self) -> usize {
        self.held.len()
    }

    #[must_use]
    pub fn merge_outstanding(&self) -> usize {
        self.held.values().filter(|kind| kind.holds_merge()).count()
    }

    #[must_use]
    pub fn entitlements_held(&self) -> u32 {
        self.held
            .values()
            .map(|kind| kind.entitlements())
            .fold(0, u32::saturating_add)
    }

    #[must_use]
    pub const fn taken(&self) -> u32 {
        self.taken
    }

    #[must_use]
    pub const fn converted(&self) -> u32 {
        self.converted
    }

    #[must_use]
    pub const fn cancelled(&self) -> u32 {
        self.cancelled
    }

    #[must_use]
    pub const fn duplicates(&self) -> u32 {
        self.duplicates
    }

    #[must_use]
    pub fn balances(&self) -> bool {
        self.taken == self.converted.saturating_add(self.cancelled) && self.held.is_empty()
    }
}
