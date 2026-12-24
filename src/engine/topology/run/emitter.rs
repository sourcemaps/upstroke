use std::collections::{BTreeMap, BTreeSet};

use crate::error::UpstrokeError;
use crate::interaction::Notifier;
use crate::ir::{Question, QuestionId};
use crate::topology::events::{FrozenQuestion, TopologyEventBody};
use crate::topology::fold::TopologyFold;
use crate::topology::registry::TaskKey;

use super::super::candidate::CandidateJournal;
use super::super::dispatch::EventEmitter;
use super::super::emit::{EmitFailure, EmitState, RunIdentity, emit};
use super::super::identity::{InvocationLedger, ReservationKind};
use super::super::integrate::IntegrationJournal;
use super::super::seams::{TimeSource, TopologyHooks};
use super::super::select::{Spend, Standing};
use super::types::{Brief, RunSeams};

pub struct RunEmitter<'a> {
    pub identity: &'a RunIdentity,
    pub state: EmitState<'a>,
    pub clock: &'a dyn TimeSource,
    pub stopped: Option<&'a str>,
    pub notifiers: &'a [&'static dyn Notifier],
}

impl EventEmitter for RunEmitter<'_> {
    fn emit(
        &mut self,
        body: TopologyEventBody,
        hooks: &mut dyn TopologyHooks,
    ) -> Result<(), EmitFailure> {
        if let Some(why) = self.stopped {
            return Err(EmitFailure::Clean(UpstrokeError::Refused {
                message: format!(
                    "nothing further is appended in this process but the record of the review \
                     passes a verification had charged: {why}. The record of what an attempt had \
                     been charged, where no event holds it yet, is appended as well"
                ),
            }));
        }
        let open_before = self.open_question_ids();
        emit(self.identity, &mut self.state, self.clock, body, hooks)?;
        self.announce_opened(&open_before);
        Ok(())
    }

    fn standing(&self, invocation: &crate::runner::InvocationId) -> Standing {
        Standing::of(self.state.fold, invocation)
    }
}

impl RunEmitter<'_> {
    fn open_question_ids(&self) -> BTreeSet<QuestionId> {
        if self.notifiers.is_empty() {
            return BTreeSet::new();
        }
        self.state
            .fold
            .open_questions()
            .map(|open| open.keys().cloned().collect())
            .unwrap_or_default()
    }

    fn announce_opened(&mut self, open_before: &BTreeSet<QuestionId>) {
        if self.notifiers.is_empty() {
            return;
        }
        let fold: &TopologyFold = self.state.fold;
        let opened: Vec<Question> = fold
            .open_questions()
            .into_iter()
            .flat_map(BTreeMap::values)
            .filter(|open| !open_before.contains(&open.question.id))
            .map(|open| announced_question(fold, &open.question))
            .collect();
        for question in &opened {
            for notifier in self.notifiers {
                if let Err(error) = notifier.ask(question) {
                    self.state.warnings.push(format!(
                        "notifier `{}` could not deliver question {}: {error}",
                        notifier.id(),
                        question.id
                    ));
                }
            }
        }
    }
}

fn announced_question(fold: &TopologyFold, frozen: &FrozenQuestion) -> Question {
    let display = fold
        .registry()
        .and_then(|registry| registry.get(frozen.key))
        .map_or_else(
            || format!("k{}", frozen.key.0),
            |entry| entry.display_id.as_str().to_owned(),
        );
    Question {
        id: frozen.id.clone(),
        kind: frozen.kind,
        affected_tasks: vec![crate::ir::TaskId(display)],
        context: frozen.context.clone(),
        options: frozen.options.clone(),
    }
}

pub(super) fn brokered(
    hooks: &mut dyn TopologyHooks,
    state: &EmitState<'_>,
    invocations: &InvocationLedger,
) {
    hooks.brokered(state.fold, state.events, state.reservations, invocations);
}

pub(super) struct RunJournal<'a, 'h> {
    pub(super) emitter: RunEmitter<'a>,
    pub(super) hooks: &'h mut dyn TopologyHooks,
    pub(super) invocations: &'h mut InvocationLedger,
}

impl CandidateJournal for RunJournal<'_, '_> {
    fn emit(&mut self, body: TopologyEventBody) -> Result<(), UpstrokeError> {
        self.emitter
            .emit(body, self.hooks)
            .map_err(|failure| failure.discharging(self.invocations))?;
        brokered(self.hooks, &self.emitter.state, self.invocations);
        Ok(())
    }

    fn fold(&self) -> &TopologyFold {
        self.emitter.state.fold
    }
}

impl IntegrationJournal for RunJournal<'_, '_> {
    fn emit(&mut self, body: TopologyEventBody) -> Result<(), UpstrokeError> {
        self.emitter
            .emit(body, self.hooks)
            .map_err(|failure| failure.discharging(self.invocations))?;
        brokered(self.hooks, &self.emitter.state, self.invocations);
        Ok(())
    }

    fn fold(&self) -> &TopologyFold {
        self.emitter.state.fold
    }

    fn hooks(&mut self) -> &mut dyn TopologyHooks {
        &mut *self.hooks
    }

    fn converted(&mut self, key: TaskKey) -> Result<(), UpstrokeError> {
        self.emitter
            .state
            .reservations
            .convert(key, ReservationKind::Integration)
    }
}

pub(super) struct IntegrationCx<'a, 'h> {
    pub(super) emitter: RunEmitter<'a>,
    pub(super) hooks: &'h mut dyn TopologyHooks,
    pub(super) invocations: &'h mut InvocationLedger,
    pub(super) spend: &'h mut Spend,
    pub(super) brief: &'h Brief,
    pub(super) seams: &'h RunSeams<'a>,
    pub(super) charged: Vec<crate::events::ReviewRecord>,
}

impl IntegrationJournal for IntegrationCx<'_, '_> {
    fn emit(&mut self, body: TopologyEventBody) -> Result<(), UpstrokeError> {
        self.emitter
            .emit(body, self.hooks)
            .map_err(|failure| failure.discharging(self.invocations))?;
        brokered(self.hooks, &self.emitter.state, self.invocations);
        Ok(())
    }

    fn fold(&self) -> &TopologyFold {
        self.emitter.state.fold
    }

    fn hooks(&mut self) -> &mut dyn TopologyHooks {
        &mut *self.hooks
    }

    fn converted(&mut self, key: TaskKey) -> Result<(), UpstrokeError> {
        self.emitter
            .state
            .reservations
            .convert(key, ReservationKind::Integration)
    }
}
