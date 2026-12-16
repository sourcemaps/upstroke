use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use crate::topology::events::{DerivedOutcome, TopologyEvent};
use crate::topology::fold::TopologyFold;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CensusBounds {
    pub originals: u32,
    pub repairs: u32,
    pub generations_per_task: u32,
    pub attempts_per_generation: u32,
    pub sequences: u32,
    pub lineages: u32,
    pub defers: u32,
    pub questions: u32,
    pub review_passes: u32,
    pub resumes: u32,
    pub max_trace: usize,
    pub max_states: usize,
}

impl CensusBounds {
    pub const fn dimensions(&self) -> [(&'static str, u32); 10] {
        [
            ("originals", self.originals),
            ("repairs", self.repairs),
            ("generations_per_task", self.generations_per_task),
            ("attempts_per_generation", self.attempts_per_generation),
            ("sequences", self.sequences),
            ("lineages", self.lineages),
            ("defers", self.defers),
            ("questions", self.questions),
            ("review_passes", self.review_passes),
            ("resumes", self.resumes),
        ]
    }
}

impl Default for CensusBounds {
    fn default() -> Self {
        Self {
            originals: 3,
            repairs: 2,
            generations_per_task: 2,
            attempts_per_generation: 2,
            sequences: 4,
            lineages: 2,
            defers: 1,
            questions: 2,
            review_passes: 1,
            resumes: 2,
            max_trace: 48,
            max_states: 20_000,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub label: String,
    pub event: TopologyEvent,
}

impl Candidate {
    pub fn new(label: impl Into<String>, event: TopologyEvent) -> Self {
        Self {
            label: label.into(),
            event,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransitionOutcome {
    Accepted { to: usize },
    Refused { reason: Arc<str> },
    Truncated,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CensusTransition {
    pub from: usize,
    pub label: Arc<str>,
    pub kind: &'static str,
    pub outcome: TransitionOutcome,
}

#[derive(Debug, Clone)]
pub struct CensusState {
    pub id: usize,
    pub trace: Vec<TopologyEvent>,
    pub fold: TopologyFold,
    pub outcome: DerivedOutcome,
}

#[derive(Debug, Clone)]
pub struct Census {
    bounds: CensusBounds,
    states: Vec<CensusState>,
    transitions: Vec<CensusTransition>,
    outgoing: Vec<std::ops::Range<usize>>,
    truncated: bool,
}

impl Census {
    pub fn explore<F>(
        start: TopologyFold,
        seed: Vec<TopologyEvent>,
        bounds: CensusBounds,
        classes: F,
    ) -> Self
    where
        F: Fn(&TopologyFold) -> Vec<Candidate>,
    {
        let mut states: Vec<CensusState> = Vec::new();
        let mut transitions: Vec<CensusTransition> = Vec::new();
        let mut outgoing: Vec<std::ops::Range<usize>> = Vec::new();
        let mut seen: BTreeMap<String, usize> = BTreeMap::new();
        let mut frontier: VecDeque<usize> = VecDeque::new();
        let mut truncated = false;
        let mut interned: BTreeMap<String, Arc<str>> = BTreeMap::new();

        seen.insert(fingerprint(&start), 0);
        states.push(CensusState {
            id: 0,
            outcome: start.derived_outcome(),
            trace: seed,
            fold: start,
        });
        outgoing.push(0..0);
        frontier.push_back(0);

        while let Some(id) = frontier.pop_front() {
            let first = transitions.len();
            let Some(state) = states.get(id) else {
                continue;
            };
            let offers = classes(&state.fold);
            if state.trace.len() >= bounds.max_trace {
                if offers
                    .iter()
                    .any(|candidate| state.fold.plan_transition(&candidate.event).is_ok())
                {
                    truncated = true;
                }
                continue;
            }
            let planned: Vec<Planned> = offers
                .into_iter()
                .map(|candidate| {
                    let kind = candidate.event.body.kind();
                    let label = intern(&mut interned, candidate.label);
                    let next = match state.fold.plan_transition(&candidate.event) {
                        Err(error) => Err(intern(&mut interned, error.to_string())),
                        Ok(delta) => {
                            let mut next = state.fold.clone();
                            next.apply_delta(delta);
                            Ok(next)
                        }
                    };
                    Planned {
                        label,
                        kind,
                        next,
                        event: candidate.event,
                    }
                })
                .collect();
            for planned in planned {
                let outcome = match planned.next {
                    Err(reason) => TransitionOutcome::Refused { reason },
                    Ok(next) => {
                        let key = fingerprint(&next);
                        match seen.get(&key) {
                            Some(existing) => TransitionOutcome::Accepted { to: *existing },
                            None if states.len() >= bounds.max_states => {
                                truncated = true;
                                TransitionOutcome::Truncated
                            }
                            None => {
                                let Some(parent) = states.get(id) else {
                                    continue;
                                };
                                let to = states.len();
                                let mut trace = parent.trace.clone();
                                trace.push(planned.event);
                                seen.insert(key, to);
                                states.push(CensusState {
                                    id: to,
                                    trace,
                                    outcome: next.derived_outcome(),
                                    fold: next,
                                });
                                outgoing.push(0..0);
                                frontier.push_back(to);
                                TransitionOutcome::Accepted { to }
                            }
                        }
                    }
                };
                transitions.push(CensusTransition {
                    from: id,
                    label: planned.label,
                    kind: planned.kind,
                    outcome,
                });
            }
            if let Some(range) = outgoing.get_mut(id) {
                *range = first..transitions.len();
            }
        }

        Self {
            bounds,
            states,
            transitions,
            outgoing,
            truncated,
        }
    }

    pub fn bounds(&self) -> CensusBounds {
        self.bounds
    }

    pub fn states(&self) -> &[CensusState] {
        &self.states
    }

    pub fn transitions(&self) -> &[CensusTransition] {
        &self.transitions
    }

    pub fn truncated(&self) -> bool {
        self.truncated
    }

    pub fn outgoing(&self, id: usize) -> impl Iterator<Item = &CensusTransition> {
        self.outgoing
            .get(id)
            .and_then(|range| self.transitions.get(range.clone()))
            .unwrap_or(&[])
            .iter()
    }

    pub fn has_legal_transition(&self, id: usize) -> bool {
        self.outgoing(id).any(|transition| {
            matches!(
                transition.outcome,
                TransitionOutcome::Accepted { .. } | TransitionOutcome::Truncated
            )
        })
    }

    pub fn accepted_labels(&self) -> BTreeSet<&str> {
        self.labels(true)
    }

    pub fn refused_labels(&self) -> BTreeSet<&str> {
        self.labels(false)
    }

    fn labels(&self, accepted: bool) -> BTreeSet<&str> {
        self.transitions
            .iter()
            .filter(|transition| {
                matches!(
                    transition.outcome,
                    TransitionOutcome::Accepted { .. } | TransitionOutcome::Truncated
                ) == accepted
            })
            .map(|transition| &*transition.label)
            .collect()
    }

    pub fn states_with(&self, outcome: &DerivedOutcome) -> Vec<&CensusState> {
        self.states
            .iter()
            .filter(|state| &state.outcome == outcome)
            .collect()
    }

    pub fn totality_audit(&self) -> TotalityAudit {
        TotalityAudit::over(&self.states)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TotalityAudit {
    pub evaluated: Vec<usize>,
    pub fold_errors: Vec<usize>,
    pub disagreements: Vec<usize>,
    pub not_ending: usize,
    pub ending: usize,
}

impl TotalityAudit {
    pub fn over(states: &[CensusState]) -> Self {
        let mut audit = Self {
            evaluated: Vec::with_capacity(states.len()),
            fold_errors: Vec::new(),
            disagreements: Vec::new(),
            not_ending: 0,
            ending: 0,
        };
        for state in states {
            audit.evaluated.push(state.id);
            let raw = state.fold.derived_outcome();
            if raw == DerivedOutcome::FoldError || state.outcome == DerivedOutcome::FoldError {
                audit.fold_errors.push(state.id);
            }
            if raw != state.outcome {
                audit.disagreements.push(state.id);
            }
            match raw {
                DerivedOutcome::NotEnding => audit.not_ending += 1,
                DerivedOutcome::Ending(_) => audit.ending += 1,
                DerivedOutcome::FoldError => {}
            }
        }
        audit
    }
}

struct Planned {
    label: Arc<str>,
    kind: &'static str,
    next: Result<TopologyFold, Arc<str>>,
    event: TopologyEvent,
}

fn fingerprint(fold: &TopologyFold) -> String {
    format!("{:?}|{:?}", fold.state(), fold.is_poisoned())
}

fn intern(table: &mut BTreeMap<String, Arc<str>>, text: String) -> Arc<str> {
    if let Some(held) = table.get(&text) {
        return Arc::clone(held);
    }
    let shared: Arc<str> = Arc::from(text.as_str());
    table.insert(text, Arc::clone(&shared));
    shared
}

#[cfg(test)]
pub(crate) mod tests;
