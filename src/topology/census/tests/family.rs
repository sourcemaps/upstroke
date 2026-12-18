#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

fn integration_path_classes(fold: &TopologyFold) -> Vec<Candidate> {
    classes(fold)
        .into_iter()
        .filter(|candidate| {
            [
                "task_dispatched/",
                "attempt_started/",
                "candidate_prepared/",
                "task_candidate_created/",
                "merge_prepared/fast/match/",
                "merge_prepared/fast/self-satisfies/",
                "task_merged/",
                "merge_rejected/conflict/",
                "run_finished/",
            ]
            .iter()
            .any(|prefix| candidate.label.starts_with(prefix))
                && !candidate.label.starts_with("attempt_started/resumed/")
        })
        .chain(amended_body_offer(fold))
        .collect()
}

pub(super) fn amended_body_offer(fold: &TopologyFold) -> Option<Candidate> {
    let offers: Vec<Candidate> = fold
        .registry()
        .map(|registry| registry.entries().to_vec())
        .unwrap_or_default()
        .into_iter()
        .map(|entry| {
            Candidate::new(
                format!("plan_amended/edit-body/{}", label(entry.key)),
                plan_amended(
                    BODY_AMENDMENT,
                    vec![crate::topology::events::AmendOp::EditSpec {
                        key: entry.key,
                        title: entry.spec.title,
                        body: AMENDED_BODY.to_owned(),
                        acceptance: entry.spec.acceptance,
                        path_hints: entry.spec.path_hints,
                    }],
                ),
            )
        })
        .collect();
    let lowest = offers.first().cloned();
    offers
        .into_iter()
        .find(|offer| fold.plan_transition(&offer.event).is_ok())
        .or(lowest)
}

pub(super) fn apply_seed_event(
    fold: &mut TopologyFold,
    trace: &mut Vec<TopologyEvent>,
    event: TopologyEvent,
) {
    let delta = fold
        .plan_transition(&event)
        .unwrap_or_else(|error| panic!("the seed applies: {error}"));
    fold.apply_delta(delta);
    trace.push(event);
}

fn carry_to_queued_candidate(
    fold: &mut TopologyFold,
    trace: &mut Vec<TopologyEvent>,
    key: TaskKey,
) {
    for event in [
        dispatch(key, 0),
        attempt_started(fold, key, 0, 1),
        candidate_prepared(key, 0, 1),
        candidate_created(key, 0),
    ] {
        apply_seed_event(fold, trace, event);
    }
}

fn carry_ready_originals(fold: &mut TopologyFold, trace: &mut Vec<TopologyEvent>) -> Vec<TaskKey> {
    let mut carried = Vec::new();
    for key in [ALEPH, BET, GIMEL] {
        if fold.ready(key) {
            carry_to_queued_candidate(fold, trace, key);
            carried.push(key);
        }
    }
    carried
}

fn engaged_originals_prefix(shape: PlanShape) -> (TopologyFold, Vec<TopologyEvent>) {
    let mut fold = started_for(shape);
    let mut trace = vec![run_started_event_for(shape)];
    let carried = carry_ready_originals(&mut fold, &mut trace);
    if let &[alone] = carried.as_slice() {
        let prepared = merge_prepared(
            &fold,
            0,
            alone,
            0,
            PreparedDisposition::Fast,
            sha("base"),
            candidate_of(alone, 0).commit_sha,
            None,
            VerificationSource::CandidatePrepared {
                key: alone,
                generation: GenerationId(0),
            },
        );
        apply_seed_event(&mut fold, &mut trace, prepared);
        let merged = task_merged(&fold, 0, alone, 0);
        apply_seed_event(&mut fold, &mut trace, merged);
        carry_ready_originals(&mut fold, &mut trace);
    }
    (fold, trace)
}

pub(super) fn seeded_census(shape: PlanShape) -> &'static Census {
    static CHAIN: OnceLock<Census> = OnceLock::new();
    static FAN_OUT: OnceLock<Census> = OnceLock::new();
    static JOIN: OnceLock<Census> = OnceLock::new();
    let cell = match shape {
        PlanShape::Chain => &CHAIN,
        PlanShape::FanOut => &FAN_OUT,
        PlanShape::Join => &JOIN,
    };
    cell.get_or_init(|| {
        let (fold, trace) = engaged_originals_prefix(shape);
        Census::explore(
            fold,
            trace,
            CensusBounds {
                max_states: 5_000,
                ..CensusBounds::default()
            },
            integration_path_classes,
        )
    })
}

pub(super) fn reached_dimensions(censuses: &[&Census]) -> BTreeMap<&'static str, u32> {
    let mut reached: BTreeMap<&'static str, u32> = CensusBounds::default()
        .dimensions()
        .iter()
        .map(|(name, _)| (*name, 0))
        .collect();
    let mut note = |name: &'static str, value: u32| {
        let held = reached.entry(name).or_insert(0);
        *held = (*held).max(value);
    };
    for census in censuses {
        for state in census.states() {
            let fold = &state.fold;
            if let Some(registry) = fold.registry() {
                let originals = registry
                    .entries()
                    .iter()
                    .filter(|entry| entry.origin == crate::topology::registry::Origin::Original)
                    .count();
                let repairs = registry.entries().len() - originals;
                let lineages: BTreeSet<TaskKey> = registry
                    .entries()
                    .iter()
                    .filter_map(|entry| entry.lineage.map(|lineage| lineage.root))
                    .collect();
                note("originals", u32::try_from(originals).unwrap_or(u32::MAX));
                note("repairs", u32::try_from(repairs).unwrap_or(u32::MAX));
                note(
                    "lineages",
                    u32::try_from(lineages.len()).unwrap_or(u32::MAX),
                );
                for entry in registry.entries() {
                    if let Some(task) = fold.task(entry.key) {
                        note(
                            "generations_per_task",
                            u32::try_from(task.generations.len()).unwrap_or(u32::MAX),
                        );
                        for generation in &task.generations {
                            note("attempts_per_generation", generation.attempts);
                        }
                    }
                }
            }
            note(
                "sequences",
                fold.next_sequence().map_or(0, |sequence| sequence.0),
            );
            if let Some(queue) = fold.queue() {
                for entry in queue.entries() {
                    note("defers", entry.defers);
                }
            }
            note(
                "questions",
                u32::try_from(fold.open_questions().map_or(0, BTreeMap::len)).unwrap_or(u32::MAX),
            );
            note("resumes", fold.epoch().map_or(0, |epoch| epoch.0));
            for event in &state.trace {
                if let TopologyEventBody::MergePrepared { data } = &event.body {
                    if let Some(verification) = &data.verification {
                        note(
                            "review_passes",
                            u32::try_from(verification.reviews.len()).unwrap_or(u32::MAX),
                        );
                    }
                }
            }
        }
    }
    reached
}

pub(super) fn census() -> &'static Census {
    static CENSUS: OnceLock<Census> = OnceLock::new();
    CENSUS.get_or_init(|| {
        Census::explore(
            started(),
            vec![run_started_event()],
            CensusBounds::default(),
            classes,
        )
    })
}

pub(super) struct FamilyMember {
    pub(super) name: &'static str,
    pub(super) shape: PlanShape,
    pub(super) census: &'static Census,
    pub(super) reaches: &'static [&'static str],
    pub(super) restricted: bool,
    pub(super) classes: fn(&TopologyFold) -> Vec<Candidate>,
}

pub(super) fn family() -> [FamilyMember; 4] {
    [
        FamilyMember {
            name: "prefix",
            shape: MAIN_SHAPE,
            census: census(),
            reaches: &[
                "originals",
                "repairs",
                "generations_per_task",
                "attempts_per_generation",
                "sequences",
                "lineages",
                "defers",
                "questions",
                "review_passes",
                "resumes",
            ],
            restricted: false,
            classes,
        },
        FamilyMember {
            name: "seeded chain: sequences, repairs",
            shape: PlanShape::Chain,
            census: seeded_census(PlanShape::Chain),
            reaches: &["sequences", "repairs"],
            restricted: true,
            classes: integration_path_classes,
        },
        FamilyMember {
            name: "seeded fan-out: sequences, repairs, lineages",
            shape: PlanShape::FanOut,
            census: seeded_census(PlanShape::FanOut),
            reaches: &["sequences", "repairs", "lineages"],
            restricted: true,
            classes: integration_path_classes,
        },
        FamilyMember {
            name: "seeded join: sequences, repairs, lineages",
            shape: PlanShape::Join,
            census: seeded_census(PlanShape::Join),
            reaches: &["sequences", "repairs", "lineages"],
            restricted: true,
            classes: integration_path_classes,
        },
    ]
}

pub(super) fn declared_bound(name: &str) -> u32 {
    CensusBounds::default()
        .dimensions()
        .iter()
        .find(|(held, _)| *held == name)
        .map(|(_, bound)| *bound)
        .unwrap_or_else(|| panic!("`{name}` is not a declared dimension"))
}

pub(super) fn every_key(fold: &TopologyFold) -> Vec<TaskKey> {
    fold.registry()
        .map(|registry| registry.entries().iter().map(|entry| entry.key).collect())
        .unwrap_or_default()
}

pub(super) fn common(fold: &TopologyFold) -> bool {
    let no_open_generation = every_key(fold).iter().all(|key| {
        fold.task(*key).is_none_or(|task| {
            task.generations
                .iter()
                .all(|generation| generation.class == GenerationClass::Closed)
        })
    });
    no_open_generation && fold.transaction().is_none()
}

pub(super) fn backoff_pending(fold: &TopologyFold) -> bool {
    let deferred_task = every_key(fold)
        .iter()
        .any(|key| fold.task_state(*key) == Some(TaskState::Deferred));
    let deferred_candidate = fold.queue().is_some_and(|queue| {
        queue
            .entries()
            .iter()
            .any(|entry| entry.verification_deferred)
    });
    deferred_task || deferred_candidate
}

pub(super) fn questions_open(fold: &TopologyFold) -> bool {
    fold.open_questions()
        .is_some_and(|questions| !questions.is_empty())
}

fn blocked(fold: &TopologyFold, key: TaskKey) -> bool {
    fold.registry()
        .and_then(|registry| registry.get(key))
        .is_some_and(|entry| {
            entry
                .deps
                .iter()
                .any(|dep| fold.task_state(*dep) == Some(TaskState::Failed) || blocked(fold, *dep))
        })
}

pub(super) fn complete_shape(fold: &TopologyFold) -> bool {
    let every_task_terminal = every_key(fold).iter().all(|key| {
        matches!(
            fold.task_state(*key),
            Some(TaskState::Merged | TaskState::Failed)
        ) || (fold.task_state(*key) == Some(TaskState::Pending) && blocked(fold, *key))
    });
    let queue_empty = fold.queue().is_none_or(|queue| queue.is_empty());
    let no_lease = fold
        .leases()
        .is_none_or(|leases| !leases.any_candidate_or_lineage());
    every_task_terminal && queue_empty && no_lease && !questions_open(fold)
}

pub(super) fn overlap_classes(fold: &TopologyFold) -> Vec<Candidate> {
    vec![
        Candidate::new("task_dispatched/aleph/g0", dispatch(ALEPH, 0)),
        Candidate::new(
            "attempt_started/aleph/g0/a1",
            attempt_started(fold, ALEPH, 0, 1),
        ),
        Candidate::new(
            "attempt_finished/succeeded/aleph/g0/a1",
            settle(
                ALEPH,
                0,
                1,
                SettlementTransition::Succeeded,
                LeaseDisposition::PredictedRetained,
            ),
        ),
        Candidate::new(
            "candidate_prepared/region-a/aleph/g0/a1",
            candidate_prepared_over(ALEPH, 0, 1, region(ALEPH)),
        ),
        Candidate::new(
            "candidate_prepared/region-ab/aleph/g0/a1",
            candidate_prepared_over(ALEPH, 0, 1, overlap_region()),
        ),
        Candidate::new(
            "task_candidate_created/aleph/g0",
            candidate_created(ALEPH, 0),
        ),
        Candidate::new(
            "merge_verification_started/aleph/g0",
            verification_started(
                0,
                ALEPH,
                0,
                "prepared/0",
                sha("moved-head"),
                sha("proposal-aleph"),
            ),
        ),
        Candidate::new(
            "merge_verification_unavailable/parked",
            verification_parked(0, ALEPH, "q-overlap-park"),
        ),
        Candidate::new(
            "run_finished/Parked",
            run_finished(fold, RunOutcome::Parked),
        ),
    ]
}
