use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::num::NonZeroU32;

use crate::error::UpstrokeError;
use crate::runner::InvocationId;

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

    pub(super) fn enqueue(
        &mut self,
        invocation: &InvocationId,
        pair: SlotPair,
    ) -> Vec<InvocationId> {
        self.pending.push_back((invocation.clone(), pair));
        self.pump()
    }

    pub(super) fn release(&mut self, invocation: &InvocationId) -> Option<Vec<InvocationId>> {
        self.holders.remove(invocation)?;
        self.released = self.released.saturating_add(1);
        Some(self.pump())
    }

    pub(super) fn withdraw(&mut self, invocation: &InvocationId) -> Option<Vec<InvocationId>> {
        let index = self
            .pending
            .iter()
            .position(|(waiting, _)| waiting == invocation)?;
        self.pending.remove(index)?;
        Some(self.pump())
    }

    pub(super) fn withdraw_all(&mut self) -> Vec<InvocationId> {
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
