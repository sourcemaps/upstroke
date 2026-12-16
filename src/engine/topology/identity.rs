use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::num::NonZeroU32;

use crate::error::{ProcessFate, UpstrokeError};
use crate::runner::invocation::{AttemptRole, SequenceRole};
use crate::runner::{AgentId, InvocationId, ProbeTarget, RunnerError};
use crate::topology::events::{AttemptNumber, GenerationId, SequenceId};
use crate::topology::registry::TaskKey;

use super::select::{Entitlements, MERGE_ENTITLEMENTS, Standing};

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotPair {
    pub agent: String,
    pub pool: Option<String>,
}

impl fmt::Display for SlotPair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.pool {
            Some(pool) => write!(f, "{{agent `{}`, pool `{pool}`}}", self.agent),
            None => write!(f, "{{agent `{}`}}", self.agent),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotLimits {
    per_agent: NonZeroU32,
    per_pool: NonZeroU32,
}

impl SlotLimits {
    pub const WIDTH_ONE: Self = Self {
        per_agent: NonZeroU32::MIN,
        per_pool: NonZeroU32::MIN,
    };

    pub fn new(per_agent: u32, per_pool: u32) -> Result<Self, UpstrokeError> {
        let limit = |key: &str, value: u32| {
            NonZeroU32::new(value).ok_or_else(|| UpstrokeError::Refused {
                message: format!(
                    "`{key} = 0` is not a slot limit: a table that grants no pair holds every \
                     request for it pending, and `permits.deadlock_freedom` requires each to be \
                     granted eventually"
                ),
            })
        };
        Ok(Self {
            per_agent: limit("max_per_agent", per_agent)?,
            per_pool: limit("max_per_pool", per_pool)?,
        })
    }

    #[must_use]
    pub fn defaulted(max_parallel: u32) -> Self {
        let limit = NonZeroU32::new(max_parallel).unwrap_or(NonZeroU32::MIN);
        Self {
            per_agent: limit,
            per_pool: limit,
        }
    }

    #[must_use]
    pub const fn per_agent(self) -> u32 {
        self.per_agent.get()
    }

    #[must_use]
    pub const fn per_pool(self) -> u32 {
        self.per_pool.get()
    }
}

#[derive(Debug)]
pub struct SlotTable {
    limits: SlotLimits,
    holders: BTreeMap<InvocationId, SlotPair>,
    pending: VecDeque<(InvocationId, SlotPair)>,
    granted: u32,
    released: u32,
}

impl Default for SlotTable {
    fn default() -> Self {
        Self::with_limits(SlotLimits::WIDTH_ONE)
    }
}

impl SlotTable {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub const fn with_limits(limits: SlotLimits) -> Self {
        Self {
            limits,
            holders: BTreeMap::new(),
            pending: VecDeque::new(),
            granted: 0,
            released: 0,
        }
    }

    #[must_use]
    pub const fn limits(&self) -> SlotLimits {
        self.limits
    }

    fn enqueue(&mut self, invocation: &InvocationId, pair: SlotPair) -> Vec<InvocationId> {
        self.pending.push_back((invocation.clone(), pair));
        self.pump()
    }

    fn release(&mut self, invocation: &InvocationId) -> Option<Vec<InvocationId>> {
        self.holders.remove(invocation)?;
        self.released = self.released.saturating_add(1);
        Some(self.pump())
    }

    fn withdraw(&mut self, invocation: &InvocationId) -> Option<Vec<InvocationId>> {
        let index = self
            .pending
            .iter()
            .position(|(waiting, _)| waiting == invocation)?;
        self.pending.remove(index)?;
        Some(self.pump())
    }

    fn withdraw_all(&mut self) -> Vec<InvocationId> {
        self.pending
            .drain(..)
            .map(|(invocation, _)| invocation)
            .collect()
    }

    fn pump(&mut self) -> Vec<InvocationId> {
        let mut granted = Vec::new();
        while let Some((_, pair)) = self.pending.front() {
            if !self.fits(pair, None) {
                break;
            }
            if let Some((invocation, pair)) = self.pending.pop_front() {
                self.grant(&invocation, pair);
                granted.push(invocation);
            }
        }
        let Some(reserved) = self.pending.front().map(|(_, pair)| pair.clone()) else {
            return granted;
        };
        let mut index = 1;
        while let Some((_, pair)) = self.pending.get(index) {
            if self.fits(pair, Some(&reserved)) {
                if let Some((invocation, pair)) = self.pending.remove(index) {
                    self.grant(&invocation, pair);
                    granted.push(invocation);
                    continue;
                }
            }
            index += 1;
        }
        granted
    }

    fn grant(&mut self, invocation: &InvocationId, pair: SlotPair) {
        self.holders.insert(invocation.clone(), pair);
        self.granted = self.granted.saturating_add(1);
    }

    fn fits(&self, pair: &SlotPair, reserved: Option<&SlotPair>) -> bool {
        let agent_reserved = reserved.is_some_and(|head| head.agent == pair.agent);
        let agent_fits = room(
            self.held_by_agent(&pair.agent),
            agent_reserved,
            self.limits.per_agent(),
        );
        let pool_fits = pair.pool.as_deref().is_none_or(|pool| {
            let pool_reserved = reserved.and_then(|head| head.pool.as_deref()) == Some(pool);
            room(
                self.held_by_pool(pool),
                pool_reserved,
                self.limits.per_pool(),
            )
        });
        agent_fits && pool_fits
    }

    #[must_use]
    pub fn holds(&self, invocation: &InvocationId) -> bool {
        self.holders.contains_key(invocation)
    }

    #[must_use]
    pub fn pair_of(&self, invocation: &InvocationId) -> Option<&SlotPair> {
        self.holders.get(invocation)
    }

    #[must_use]
    pub fn is_pending(&self, invocation: &InvocationId) -> bool {
        self.pending
            .iter()
            .any(|(waiting, _)| waiting == invocation)
    }

    #[must_use]
    pub fn head(&self) -> Option<&InvocationId> {
        self.pending.front().map(|(invocation, _)| invocation)
    }

    #[must_use]
    pub fn reserved(&self) -> Option<&SlotPair> {
        self.pending.front().map(|(_, pair)| pair)
    }

    #[must_use]
    pub fn holders(&self) -> Vec<&InvocationId> {
        self.holders.keys().collect()
    }

    #[must_use]
    pub fn pending(&self) -> Vec<&InvocationId> {
        self.pending
            .iter()
            .map(|(invocation, _)| invocation)
            .collect()
    }

    #[must_use]
    pub fn held_by_agent(&self, agent: &str) -> u32 {
        count(self.holders.values().filter(|held| held.agent == agent))
    }

    #[must_use]
    pub fn held_by_pool(&self, pool: &str) -> u32 {
        count(
            self.holders
                .values()
                .filter(|held| held.pool.as_deref() == Some(pool)),
        )
    }

    #[must_use]
    pub fn blocking(&self, pair: &SlotPair) -> Vec<&InvocationId> {
        self.holders
            .iter()
            .filter(|(_, held)| {
                held.agent == pair.agent
                    || (held.pool.is_some() && held.pool.as_deref() == pair.pool.as_deref())
            })
            .map(|(invocation, _)| invocation)
            .collect()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.holders.is_empty() && self.pending.is_empty()
    }

    #[must_use]
    pub const fn granted(&self) -> u32 {
        self.granted
    }

    #[must_use]
    pub const fn released(&self) -> u32 {
        self.released
    }

    #[must_use]
    pub fn balances(&self) -> bool {
        self.granted == self.released && self.is_empty()
    }
}

fn room(held: u32, reserved: bool, limit: u32) -> bool {
    held.saturating_add(u32::from(reserved)) < limit
}

fn count<T>(items: impl Iterator<Item = T>) -> u32 {
    u32::try_from(items.count()).unwrap_or(u32::MAX)
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admission {
    Runnable,
    Granted,
    Pending,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InvocationEnd {
    Completed,
    Failed { fate: ProcessFate, detail: String },
}

impl InvocationEnd {
    #[must_use]
    pub fn of<T>(outcome: &Result<T, RunnerError>) -> Self {
        match outcome {
            Ok(_) => Self::Completed,
            Err(error) => Self::Failed {
                fate: error.fate,
                detail: error.to_string(),
            },
        }
    }

    #[must_use]
    pub const fn unresolved(&self) -> bool {
        matches!(
            self,
            Self::Failed {
                fate: ProcessFate::Unresolved,
                ..
            }
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Registration {
    Pending,
    Running,
    Completed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Settlement {
    Completed,
    Cancelled,
}

#[derive(Debug)]
struct Entry {
    invocation: InvocationId,
    state: Registration,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Ends {
    #[default]
    Inline,
    Reported,
}

#[derive(Debug, Default)]
pub struct InvocationLedger {
    entries: BTreeMap<String, Entry>,
    duplicates: u32,
    slots: SlotTable,
    ends: Ends,
}

impl InvocationLedger {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with_limits(limits: SlotLimits) -> Self {
        Self {
            entries: BTreeMap::new(),
            duplicates: 0,
            slots: SlotTable::with_limits(limits),
            ends: Ends::Inline,
        }
    }

    #[must_use]
    pub fn for_pipelines(limits: SlotLimits) -> Self {
        Self {
            ends: Ends::Reported,
            ..Self::with_limits(limits)
        }
    }

    pub fn register(&mut self, invocation: &InvocationId) -> Result<(), UpstrokeError> {
        if is_slotted(invocation) {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "`{invocation}` is slotted and registers with its pair: \
                     `permits.agent_pool_slots` gives every agent CLI invocation its atomic \
                     `{{agent, pool?}}` pair"
                ),
            });
        }
        self.open(invocation, Registration::Running)
    }

    pub fn register_slotted(
        &mut self,
        invocation: &InvocationId,
        pair: SlotPair,
        standing: &Standing,
    ) -> Result<Admission, UpstrokeError> {
        if !is_slotted(invocation) {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "`{invocation}` is a gate or the shell probe and acquires no slot: \
                     `permits.agent_pool_slots` excludes both by name"
                ),
            });
        }
        standing.admits(invocation)?;
        self.open(invocation, Registration::Pending)?;
        let granted = self.slots.enqueue(invocation, pair);
        self.run_granted(&granted);
        Ok(if self.slots.holds(invocation) {
            Admission::Granted
        } else {
            Admission::Pending
        })
    }

    pub fn register_at_once(
        &mut self,
        invocation: &InvocationId,
        slots: Option<(SlotPair, &Standing)>,
    ) -> Result<(), UpstrokeError> {
        let Some((pair, standing)) = slots else {
            return self.register(invocation);
        };
        let wanted = pair.clone();
        if self.register_slotted(invocation, pair, standing)? != Admission::Pending {
            return Ok(());
        }
        let mut waits_on: Vec<String> = self
            .slots
            .blocking(&wanted)
            .into_iter()
            .map(|holder| format!("held by `{holder}`"))
            .collect();
        if let Some(head) = self.slots.head().filter(|head| *head != invocation) {
            waits_on.push(format!("reserved by the pending head `{head}`"));
        }
        let withdrawn = self.cancel(invocation).map(drop);
        Err(UpstrokeError::Refused {
            message: format!(
                "`{invocation}` would wait for its pair {wanted} ({}). INV-18: \"The coordinator \
                 never blocks on an entitlement, provisional reservation, or slot\", and this is \
                 the synchronous substrate, where the coordinator runs the invocation itself, so \
                 a pair it cannot be granted at once is a hold a caller leaked. The request was \
                 withdrawn and nothing was spawned",
                waits_on.join("; ")
            ),
        }
        .with_cleanup(withdrawn))
    }

    fn open(
        &mut self,
        invocation: &InvocationId,
        state: Registration,
    ) -> Result<(), UpstrokeError> {
        let key = invocation.render();
        if self.entries.contains_key(&key) {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "`{key}` is already registered: two processes would share one identity"
                ),
            });
        }
        self.entries.insert(
            key,
            Entry {
                invocation: invocation.clone(),
                state,
            },
        );
        Ok(())
    }

    fn run_granted(&mut self, granted: &[InvocationId]) {
        for invocation in granted {
            if let Some(entry) = self.entries.get_mut(&invocation.render()) {
                entry.state = Registration::Running;
            }
        }
    }

    pub fn complete(
        &mut self,
        invocation: &InvocationId,
    ) -> Result<Vec<InvocationId>, UpstrokeError> {
        self.settle(invocation, Settlement::Completed)
    }

    pub fn cancel(
        &mut self,
        invocation: &InvocationId,
    ) -> Result<Vec<InvocationId>, UpstrokeError> {
        self.settle(invocation, Settlement::Cancelled)
    }

    pub fn end(
        &mut self,
        invocation: &InvocationId,
        end: &InvocationEnd,
    ) -> Result<Vec<InvocationId>, UpstrokeError> {
        match end {
            InvocationEnd::Completed => self.complete(invocation),
            InvocationEnd::Failed { .. } if end.unresolved() => self.keep(invocation),
            InvocationEnd::Failed { .. } => self.cancel(invocation),
        }
    }

    fn keep(&mut self, invocation: &InvocationId) -> Result<Vec<InvocationId>, UpstrokeError> {
        let key = invocation.render();
        let Some(entry) = self.entries.get(&key) else {
            return Err(UpstrokeError::Refused {
                message: format!("`{key}` was settled without ever being registered"),
            });
        };
        match entry.state {
            Registration::Running => Ok(Vec::new()),
            Registration::Completed | Registration::Cancelled => {
                self.duplicates = self.duplicates.saturating_add(1);
                Ok(Vec::new())
            }
            Registration::Pending => Err(UpstrokeError::Refused {
                message: format!(
                    "`{key}` is still waiting for its slot pair, so no process of it ran and none \
                     can have been left unresolved"
                ),
            }),
        }
    }

    fn settle(
        &mut self,
        invocation: &InvocationId,
        to: Settlement,
    ) -> Result<Vec<InvocationId>, UpstrokeError> {
        let key = invocation.render();
        let Some(entry) = self.entries.get_mut(&key) else {
            return Err(UpstrokeError::Refused {
                message: format!("`{key}` was settled without ever being registered"),
            });
        };
        let granted = match (entry.state, to) {
            (Registration::Completed | Registration::Cancelled, _) => {
                self.duplicates = self.duplicates.saturating_add(1);
                return Ok(Vec::new());
            }
            (Registration::Pending, Settlement::Completed) => {
                return Err(UpstrokeError::Refused {
                    message: format!(
                        "`{key}` is still waiting for its slot pair, so no process of it ran and \
                         it cannot complete; `permits.protocol` removes a pending request by \
                         cancelling it"
                    ),
                });
            }
            (Registration::Pending, Settlement::Cancelled) => {
                entry.state = Registration::Cancelled;
                self.slots.withdraw(invocation)
            }
            (Registration::Running, _) => {
                entry.state = match to {
                    Settlement::Completed => Registration::Completed,
                    Settlement::Cancelled => Registration::Cancelled,
                };
                self.slots.release(invocation)
            }
        }
        .unwrap_or_default();
        self.run_granted(&granted);
        Ok(granted)
    }

    pub fn cancel_all_running(&mut self) -> usize {
        let withdrawn = self.withdraw_pending();
        let running: Vec<InvocationId> = self
            .entries
            .values()
            .filter(|entry| entry.state == Registration::Running)
            .map(|entry| entry.invocation.clone())
            .collect();
        for invocation in &running {
            if let Some(entry) = self.entries.get_mut(&invocation.render()) {
                entry.state = Registration::Cancelled;
            }
            drop(self.slots.release(invocation));
        }
        withdrawn.saturating_add(running.len())
    }

    pub fn cancel_after_append_error(&mut self) -> usize {
        match self.ends {
            Ends::Inline => self.cancel_all_running(),
            Ends::Reported => self.withdraw_pending(),
        }
    }

    pub fn withdraw_pending(&mut self) -> usize {
        let withdrawn = self.slots.withdraw_all();
        for invocation in &withdrawn {
            if let Some(entry) = self.entries.get_mut(&invocation.render()) {
                entry.state = Registration::Cancelled;
            }
        }
        withdrawn.len()
    }

    #[must_use]
    pub const fn duplicates(&self) -> u32 {
        self.duplicates
    }

    #[must_use]
    pub fn completed(&self) -> usize {
        self.count(Registration::Completed)
    }

    #[must_use]
    pub fn cancelled(&self) -> usize {
        self.count(Registration::Cancelled)
    }

    #[must_use]
    pub fn registered(&self) -> usize {
        self.entries.len()
    }

    fn count(&self, state: Registration) -> usize {
        self.entries
            .values()
            .filter(|entry| entry.state == state)
            .count()
    }

    #[must_use]
    pub fn balances(&self) -> bool {
        self.entries
            .values()
            .all(|entry| !matches!(entry.state, Registration::Pending | Registration::Running))
            && self.slots.balances()
    }

    #[must_use]
    pub fn running(&self) -> Vec<&str> {
        self.in_state(Registration::Running)
    }

    #[must_use]
    pub fn settled(&self, invocation: &InvocationId) -> bool {
        self.entries.get(&invocation.render()).is_some_and(|entry| {
            matches!(
                entry.state,
                Registration::Completed | Registration::Cancelled
            )
        })
    }

    #[must_use]
    pub fn pending(&self) -> Vec<&str> {
        self.in_state(Registration::Pending)
    }

    fn in_state(&self, state: Registration) -> Vec<&str> {
        self.entries
            .iter()
            .filter(|(_, entry)| entry.state == state)
            .map(|(key, _)| key.as_str())
            .collect()
    }

    #[must_use]
    pub const fn slots(&self) -> &SlotTable {
        &self.slots
    }
}

#[cfg(test)]
mod tests;
