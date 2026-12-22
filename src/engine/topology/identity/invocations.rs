use std::collections::BTreeMap;

use crate::error::{ProcessFate, UpstrokeError};
use crate::runner::{InvocationId, RunnerError};

use super::super::select::Standing;
use super::is_slotted;
use super::slots::{SlotLimits, SlotPair, SlotTable};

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
