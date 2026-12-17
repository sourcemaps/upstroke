mod budget;
mod entitlements;

pub use self::budget::{Breach, Ceiling, IntegrationReviews, Spend};
pub use self::entitlements::{Entitlements, Holds, MERGE_ENTITLEMENTS, Standing};

use crate::error::UpstrokeError;
use crate::events::RunOutcome;
use crate::ir::QuestionId;
use crate::topology::events::{
    AttemptNumber, BudgetExceeded4, CandidateRef, DerivedOutcome, Epoch, GenerationId,
};
use crate::topology::fold::{GenerationClass, TopologyFold};
use crate::topology::registry::TaskKey;

#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Poisoned,
    BudgetExceeded(Box<BudgetExceeded4>),
    Integrate {
        candidate: Box<CandidateRef>,
    },
    Retry {
        key: TaskKey,
        generation: GenerationId,
        attempt: AttemptNumber,
    },
    Dispatch {
        key: TaskKey,
        generation: GenerationId,
        continuing: bool,
    },
    RepairDispatch {
        key: TaskKey,
        generation: GenerationId,
        continuing: bool,
    },
    Backoff,
    HardBlock {
        questions: Vec<QuestionId>,
    },
    Closure(DerivedOutcome),
    NotStarted,
    Finished(RunOutcome),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Admitted {
    BudgetExceeded(Box<BudgetExceeded4>),
    Integrate {
        candidate: Box<CandidateRef>,
    },
    Retry {
        key: TaskKey,
        generation: GenerationId,
        attempt: AttemptNumber,
    },
    Dispatch {
        key: TaskKey,
        generation: GenerationId,
        continuing: bool,
    },
    RepairDispatch {
        key: TaskKey,
        generation: GenerationId,
        continuing: bool,
    },
    Backoff,
    HardBlock {
        questions: Vec<QuestionId>,
    },
    Closure(DerivedOutcome),
    ApproveSpend {
        key: TaskKey,
    },
}

#[must_use]
pub fn select(fold: &TopologyFold, ceiling: &Ceiling, spend: &Spend) -> Step {
    if fold.is_poisoned() {
        return Step::Poisoned;
    }
    if let Some(outcome) = fold.finished() {
        return Step::Finished(outcome.clone());
    }
    let Some(epoch) = fold.epoch() else {
        return Step::NotStarted;
    };

    if fold.run_is_ending() {
        return Step::Closure(fold.derived_outcome());
    }

    if let Some(candidate) = eligible_integration(fold) {
        return match ceiling.run_breach(spend) {
            Some(breach) => budget_exceeded(epoch, breach, None),
            None => Step::Integrate {
                candidate: Box::new(candidate),
            },
        };
    }
    if let Some((key, generation, attempt)) = first_ready_retry(fold) {
        return ceiling_or(ceiling, spend, epoch, key, || Step::Retry {
            key,
            generation,
            attempt,
        });
    }
    if let Some((key, generation, continuing)) = first_ready(fold) {
        if is_repair(fold, key) {
            return ceiling_or(ceiling, spend, epoch, key, || Step::RepairDispatch {
                key,
                generation,
                continuing,
            });
        }
        return ceiling_or(ceiling, spend, epoch, key, || Step::Dispatch {
            key,
            continuing,
            generation,
        });
    }
    if backoff_pending(fold) {
        return Step::Backoff;
    }
    if fold.questions_open() {
        return Step::HardBlock {
            questions: open_questions(fold),
        };
    }
    Step::Closure(fold.derived_outcome())
}

pub fn checkpoint(step: Step) -> Result<Admitted, UpstrokeError> {
    match step {
        Step::BudgetExceeded(exceeded) => Ok(Admitted::BudgetExceeded(exceeded)),
        Step::Retry {
            key,
            generation,
            attempt,
        } => Ok(Admitted::Retry {
            key,
            generation,
            attempt,
        }),
        Step::Dispatch {
            key,
            generation,
            continuing,
        } => Ok(Admitted::Dispatch {
            key,
            generation,
            continuing,
        }),
        Step::Integrate { candidate } => Ok(Admitted::Integrate { candidate }),
        Step::Backoff => Ok(Admitted::Backoff),
        Step::HardBlock { questions } => Ok(Admitted::HardBlock { questions }),
        Step::RepairDispatch {
            key,
            generation,
            continuing,
        } => Ok(Admitted::RepairDispatch {
            key,
            generation,
            continuing,
        }),
        Step::Closure(outcome) => Ok(Admitted::Closure(outcome)),
        Step::NotStarted => Err(UpstrokeError::Refused {
            message: "the run has not started: nothing is admitted from a fold with no \
                      `run_started`, and nothing was appended"
                .to_owned(),
        }),
        Step::Finished(outcome) => Err(UpstrokeError::Refused {
            message: format!(
                "this run already finished as `{}`, and continuation of a finished run is \
                 refused after finalization; nothing was appended",
                super::report::outcome_label(&outcome)
            ),
        }),
        Step::Poisoned => Err(UpstrokeError::Refused {
            message: "an append returned an error and this process's fold is poisoned: nothing \
                      further is selected, and no report, cleanup or question payload is derived \
                      from it"
                .to_owned(),
        }),
    }
}

fn eligible_integration(fold: &TopologyFold) -> Option<CandidateRef> {
    fold.eligible_integration_candidate().cloned()
}

fn first_ready_retry(fold: &TopologyFold) -> Option<(TaskKey, GenerationId, AttemptNumber)> {
    keys(fold).find_map(|key| {
        if !fold.ready_retry(key) {
            return None;
        }
        let generation = open_generation(fold, key)?;
        let task = fold.task(key)?;
        let open = task.generations.iter().find(|held| held.id == generation)?;
        matches!(open.class, GenerationClass::RetainedIdle { .. }).then(|| {
            (
                key,
                generation,
                AttemptNumber(open.attempts.saturating_add(1)),
            )
        })
    })
}

fn first_ready(fold: &TopologyFold) -> Option<(TaskKey, GenerationId, bool)> {
    keys(fold).find_map(|key| {
        if let Some(generation) = fold.eligible_continuation(key) {
            return Some((key, generation, true));
        }
        if !fold.ready(key) {
            return None;
        }
        let task = fold.task(key)?;
        let Ok(generation) = u32::try_from(task.generations.len()) else {
            return None;
        };
        Some((key, GenerationId(generation), false))
    })
}

fn is_repair(fold: &TopologyFold, key: TaskKey) -> bool {
    fold.registry()
        .and_then(|registry| registry.get(key))
        .is_some_and(|entry| entry.origin == crate::topology::registry::Origin::MergeRepair)
}

fn open_generation(fold: &TopologyFold, key: TaskKey) -> Option<GenerationId> {
    fold.task(key)?
        .generations
        .iter()
        .find(|generation| generation.class != GenerationClass::Closed)
        .map(|generation| generation.id)
}

fn keys(fold: &TopologyFold) -> impl DoubleEndedIterator<Item = TaskKey> {
    TaskKey::range(fold.registry().map_or(0, |registry| registry.len()))
}

fn backoff_pending(fold: &TopologyFold) -> bool {
    !fold.run_is_ending() && fold.backoff_pending()
}

fn open_questions(fold: &TopologyFold) -> Vec<QuestionId> {
    fold.open_questions()
        .map(|questions| questions.keys().cloned().collect())
        .unwrap_or_default()
}

fn ceiling_or(
    ceiling: &Ceiling,
    spend: &Spend,
    epoch: Epoch,
    key: TaskKey,
    admitted: impl FnOnce() -> Step,
) -> Step {
    match ceiling.breach(spend, key) {
        Some(breach) => budget_exceeded(epoch, breach, Some(key)),
        None => admitted(),
    }
}

fn budget_exceeded(epoch: Epoch, breach: Breach, key: Option<TaskKey>) -> Step {
    Step::BudgetExceeded(Box::new(BudgetExceeded4 {
        epoch,
        budget: breach.budget,
        limit_usd: breach.limit_usd,
        spent_usd: breach.spent_usd,
        key,
    }))
}

#[cfg(test)]
mod tests;
