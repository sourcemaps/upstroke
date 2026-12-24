#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use super::*;
use crate::engine::topology::identity::{AttemptIdentities, SequenceIdentities};
use crate::engine::topology::scaffold::Ran;
use crate::runner::invocation::SequenceRole;

fn started_log(wide: &Wide) -> Vec<(String, Vec<String>, String)> {
    wide.env
        .runner
        .ran()
        .into_iter()
        .map(|ran| {
            let workspace = ran
                .workspace
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default()
                .to_owned();
            (ran.invocation.render(), ran.durable_at_spawn, workspace)
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Owner {
    Worktree(u32, u32),
    AttemptSnapshot(u32, u32, u32, String),
    SequenceSnapshot(u32, String),
}

fn owner_of(invocation: &InvocationId) -> Option<Owner> {
    match invocation {
        InvocationId::Attempt {
            key,
            generation,
            attempt,
            role,
            ..
        } => Some(match role {
            AttemptRole::Worker => Owner::Worktree(key.0, generation.0),
            AttemptRole::Gate(_) => {
                Owner::AttemptSnapshot(key.0, generation.0, attempt.0, "gates".to_owned())
            }
            AttemptRole::ReviewPass(pass) | AttemptRole::ReviewReask(pass) => {
                Owner::AttemptSnapshot(key.0, generation.0, attempt.0, format!("review{pass}"))
            }
        }),
        InvocationId::Sequence { sequence, role, .. } => Some(match role {
            SequenceRole::Gate(_) => Owner::SequenceSnapshot(sequence.0, "integration".to_owned()),
            SequenceRole::ReviewPass(pass) | SequenceRole::ReviewReask(pass) => {
                Owner::SequenceSnapshot(sequence.0, format!("review{pass}"))
            }
        }),
        InvocationId::Probe { .. } => None,
    }
}

pub(super) fn aliases(
    events: &[TopologyEvent],
    ran: &[Ran],
) -> (Vec<String>, BTreeMap<&'static str, usize>) {
    let mut found = Vec::new();
    let mut counted: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut ids = BTreeSet::new();
    for entry in ran {
        if !ids.insert(entry.invocation.render()) {
            found.push(format!("InvocationId `{}` started twice", entry.invocation));
        }
    }
    counted.insert("invocations", ids.len());

    let mut paths: BTreeMap<PathBuf, Owner> = BTreeMap::new();
    let mut owners: BTreeMap<Owner, PathBuf> = BTreeMap::new();
    for entry in ran {
        let Some(owner) = owner_of(&entry.invocation) else {
            continue;
        };
        if let Some(earlier) = paths.insert(entry.workspace.clone(), owner.clone()) {
            if earlier != owner {
                found.push(format!(
                    "{} is used by {earlier:?} and by {owner:?}",
                    entry.workspace.display()
                ));
            }
        }
        if let Some(earlier) = owners.insert(owner.clone(), entry.workspace.clone()) {
            if earlier != entry.workspace {
                found.push(format!(
                    "{owner:?} ran in {} and in {}",
                    earlier.display(),
                    entry.workspace.display()
                ));
            }
        }
    }
    counted.insert(
        "worktrees",
        owners
            .keys()
            .filter(|owner| matches!(owner, Owner::Worktree(..)))
            .count(),
    );
    counted.insert(
        "snapshots",
        owners
            .keys()
            .filter(|owner| !matches!(owner, Owner::Worktree(..)))
            .count(),
    );

    let mut generations = BTreeSet::new();
    let mut attempts = BTreeSet::new();
    let mut settled: BTreeMap<(u32, u32, u32), usize> = BTreeMap::new();
    let mut candidates: BTreeSet<String> = BTreeSet::new();
    let mut queued: Vec<u32> = Vec::new();
    let mut sequences: BTreeMap<u32, u32> = BTreeMap::new();
    let mut sequence_order: Vec<u32> = Vec::new();
    let mut pins: BTreeSet<String> = BTreeSet::new();
    let mut integrated: Vec<u32> = Vec::new();
    let mut merged: BTreeMap<u32, usize> = BTreeMap::new();
    for event in events {
        match &event.body {
            TopologyEventBody::TaskDispatched { data } => {
                if !generations.insert((data.key.0, data.generation.0)) {
                    found.push(format!(
                        "task {} generation {} was dispatched twice",
                        data.key.0, data.generation.0
                    ));
                }
            }
            TopologyEventBody::AttemptStarted { data } => {
                if !attempts.insert((data.key.0, data.generation.0, data.attempt.0)) {
                    found.push(format!(
                        "attempt {} of task {} generation {} started twice",
                        data.attempt.0, data.key.0, data.generation.0
                    ));
                }
            }
            TopologyEventBody::AttemptFinished { data } => {
                *settled
                    .entry((data.key.0, data.generation.0, data.attempt.0))
                    .or_default() += 1;
            }
            TopologyEventBody::CandidatePrepared { data } => {
                *settled
                    .entry((data.key.0, data.generation.0, data.attempt.attempt))
                    .or_default() += 1;
            }
            TopologyEventBody::AttemptInterrupted { data } => {
                *settled
                    .entry((data.key.0, data.generation.0, data.attempt.0))
                    .or_default() += 1;
            }
            TopologyEventBody::TaskCandidateCreated { data } => {
                if !candidates.insert(data.candidate.candidate_ref.0.clone()) {
                    found.push(format!(
                        "candidate ref `{}` was created twice",
                        data.candidate.candidate_ref.0
                    ));
                }
                queued.push(data.candidate.key.0);
            }
            TopologyEventBody::MergeVerificationStarted { data } => {
                if let Some(earlier) = sequences.insert(data.sequence.0, data.candidate.key.0) {
                    found.push(format!(
                        "sequence {} was claimed by tasks {earlier} and {}",
                        data.sequence.0, data.candidate.key.0
                    ));
                }
                sequence_order.push(data.sequence.0);
            }
            TopologyEventBody::MergePrepared { data } => {
                match sequences.get(&data.sequence.0) {
                    Some(key) if *key != data.key.0 => found.push(format!(
                        "sequence {} verified task {key} and prepared task {}",
                        data.sequence.0, data.key.0
                    )),
                    Some(_) => {}
                    None => {
                        sequences.insert(data.sequence.0, data.key.0);
                        sequence_order.push(data.sequence.0);
                    }
                }
                if let Some(pin) = &data.prepared_ref {
                    if !pins.insert(pin.0.clone()) {
                        found.push(format!("prepared pin `{}` was taken twice", pin.0));
                    }
                }
                integrated.push(data.key.0);
            }
            TopologyEventBody::TaskMerged { data } => {
                *merged.entry(data.sequence.0).or_default() += 1;
            }
            _ => {}
        }
    }
    for ((key, generation, attempt), times) in &settled {
        if *times != 1 {
            found.push(format!(
                "attempt {attempt} of task {key} generation {generation} was settled \
                 {times} times"
            ));
        }
    }
    if attempts.len() != settled.len() {
        found.push(format!(
            "{} attempts started and {} settled",
            attempts.len(),
            settled.len()
        ));
    }
    if sequence_order
        .windows(2)
        .any(|pair| matches!(pair, [earlier, later] if earlier >= later))
    {
        found.push(format!("sequences out of order: {sequence_order:?}"));
    }
    if integrated != queued {
        found.push(format!(
            "queue positions: integrated {integrated:?}, queued {queued:?}"
        ));
    }
    if merged.values().any(|times| *times != 1) {
        found.push(format!("a sequence merged more than once: {merged:?}"));
    }
    counted.insert("generations", generations.len());
    counted.insert("attempts", attempts.len());
    counted.insert("candidate_refs", candidates.len());
    counted.insert("sequences", sequences.len());
    counted.insert("prepared_pins", pins.len());
    counted.insert("queue_positions", queued.len());
    (found, counted)
}

pub(super) fn run_seeded_runs_alias_no_task_generation_attempt_invocation_snapshot_ref_pin_sequence_or_queue_position()
 {
    let tasks = mixed();
    let mut seeds = Vec::new();
    let mut retried_beside = 0_usize;
    for seed in scheduled_here(0..8, &[0]) {
        let tag = format!("interleaving-st04-{seed}");
        let run = seeded_run(
            Shape::of(tag, &tasks, two_reviewers(), holding(&tasks, &BETA_RETRIES)),
            seed,
            Adverse::Seeded,
            None,
        );
        let SeededRun {
            mut wide,
            points,
            outcome,
            ..
        } = run;
        let progress = outcome.unwrap_or_else(|error| panic!("seed {seed}: {error}"));
        assert_eq!(outcome_of(&progress), RunOutcome::Complete, "seed {seed}");
        let events = wide.env.durable_events();
        let ran = wide.env.runner.ran();
        let (found, counted) = aliases(&events, &ran);
        assert!(found.is_empty(), "seed {seed}: {found:#?}");
        let beta_gates: Vec<String> = ran
            .iter()
            .filter(|entry| {
                attempt_key(&entry.invocation) == Some(1)
                    && matches!(role_of(&entry.invocation), Some(AttemptRole::Gate(_)))
            })
            .filter_map(|entry| {
                entry
                    .workspace
                    .file_name()
                    .and_then(|name| name.to_str())
                    .map(str::to_owned)
            })
            .collect();
        assert_eq!(
            beta_gates,
            gate_snapshot_names(&wide.env.fixture.manager, 1, 0, &[1, 2]),
            "seed {seed}: ST-15 — beta's retry re-gated on a fresh snapshot of its own"
        );
        let retry_beside = points.iter().any(|point| {
            point.invoking.iter().any(|held| {
                matches!(held, InvocationId::Attempt { key: TaskKey(1), attempt, .. }
                    if attempt.0 == 2)
            }) && point
                .invoking
                .iter()
                .any(|held| attempt_key(held) != Some(1))
        });
        retried_beside += usize::from(retry_beside);
        assert_eq!(
            counted.get("attempts"),
            Some(&5),
            "seed {seed}: four first attempts and beta's retry: {counted:?}"
        );
        assert!(
            counted
                .get("sequences")
                .is_some_and(|sequences| *sequences == 4),
            "seed {seed}: one sequence per task: {counted:?}"
        );
        assert_eq!(
            wide.run.reservations_peak(),
            1,
            "seed {seed}: at most one provisional reservation was ever outstanding"
        );
        assert!(
            points.iter().map(|point| point.invoking.len()).max() >= Some(3),
            "seed {seed}: three processes were in flight at once"
        );
        let ledger = wide.run.broker_mut().invocations();
        assert_eq!(
            ledger.registered(),
            ran.len(),
            "seed {seed}: every process registered once under its own InvocationId"
        );
        assert_eq!(ledger.duplicates(), 0, "seed {seed}");
        assert!(ledger.balances(), "seed {seed}");
        seeds.push(serde_json::json!({
            "seed": seed,
            "st15_retry_process_beside_another_task": retry_beside,
            "distinct": counted,
            "points": points.len(),
            "widest": points.iter().map(|point| point.invoking.len()).max(),
        }));
    }
    assert!(
        retried_beside > 0,
        "ST-15: beta's retry ran beside another task's process in some seed"
    );
    export(
        "seam/ST-04",
        &serde_json::json!({
            "row": "ST-04",
            "plan": "alpha, beta, gamma independent; delta after alpha; beta's first gate \
                     fails, so beta retries in its generation; two reviewers per attempt \
                     and per verification",
            "width": 3,
            "seeds": seeds,
            "checked": [
                "every process's InvocationId distinct over the whole run",
                "every task worktree and snapshot path used by exactly one owner, and \
                 every owner in exactly one path",
                "each generation dispatched once, each attempt started once and settled \
                 once",
                "each candidate ref created once, each prepared pin taken once",
                "each sequence claimed by one candidate, sequences in log order",
                "queue positions: integration in task_candidate_created order, each \
                 sequence merged once",
                "at most one provisional reservation outstanding at any time"
            ],
        }),
    );
}

fn mismatched(identity: &Identity) -> Identity {
    match identity {
        Identity::Attempt {
            key,
            generation,
            attempt,
        } => Identity::Attempt {
            key: *key,
            generation: *generation,
            attempt: AttemptNumber(attempt.0 + 1),
        },
        Identity::Verification {
            sequence,
            candidate,
        } => Identity::Verification {
            sequence: SequenceId(sequence.0 + 1),
            candidate: candidate.clone(),
        },
    }
}

fn duplicating(crossed: std::rc::Rc<std::cell::Cell<usize>>) -> Inject<'static> {
    let mut seen: BTreeMap<PipelineId, Identity> = BTreeMap::new();
    Box::new(move |view, released, dice| {
        seen.extend(view.live.iter().cloned());
        let owner = |invocation: &InvocationId| {
            view.live
                .iter()
                .find(|(_, identity)| identity.owns(invocation))
                .map(|(pipeline, _)| *pipeline)
        };
        match dice.below(6) {
            0 => {
                let settled: Vec<&InvocationId> = released
                    .iter()
                    .filter(|invocation| !view.invoking.contains(invocation))
                    .collect();
                let owned: Vec<&InvocationId> = settled
                    .iter()
                    .copied()
                    .filter(|invocation| owner(invocation).is_some())
                    .collect();
                let from = if owned.is_empty() || dice.below(4) == 0 {
                    settled
                } else {
                    owned
                };
                let invocation = (*from.get(dice.below(from.len()))?).clone();
                Some(ToCoordinator::Ended {
                    pipeline: owner(&invocation).unwrap_or(PipelineId(0)),
                    invocation,
                    end: InvocationEnd::Completed,
                })
            }
            1 => {
                let invocation = view.invoking.get(dice.below(view.invoking.len()))?.clone();
                Some(ToCoordinator::Ended {
                    pipeline: owner(&invocation)?,
                    invocation,
                    end: InvocationEnd::Completed,
                })
            }
            2 => {
                let (pipeline, _) = view.live.get(dice.below(view.live.len()))?;
                Some(ToCoordinator::SnapshotEnd {
                    pipeline: *pipeline,
                })
            }
            3 => {
                let retired: Vec<(&PipelineId, &Identity)> = seen
                    .iter()
                    .filter(|(pipeline, _)| !view.live.iter().any(|(live, _)| live == *pipeline))
                    .collect();
                let (pipeline, identity) = match retired.get(dice.below(retired.len())) {
                    Some((pipeline, identity)) => (**pipeline, (*identity).clone()),
                    None => {
                        let (_, identity) = view.live.get(dice.below(view.live.len()))?;
                        (PipelineId(0), identity.clone())
                    }
                };
                Some(ToCoordinator::Judged {
                    pipeline,
                    identity,
                    outcome: Ok(forged()),
                    charged: super::super::scheduling::forged_charge(),
                })
            }
            4 => {
                let (pipeline, identity) = view.live.get(dice.below(view.live.len()))?;
                let invocation = match identity {
                    Identity::Attempt {
                        key,
                        generation,
                        attempt,
                    } => AttemptIdentities::new(*key, *generation, *attempt).gate(0, 99),
                    Identity::Verification { sequence, .. } => {
                        SequenceIdentities::new(*sequence).gate(0, 99)
                    }
                };
                let (reply, _) = oneshot::channel();
                Some(ToCoordinator::Admit {
                    pipeline: *pipeline,
                    invocation,
                    pair: None,
                    reply,
                })
            }
            _ => {
                let (pipeline, identity) = view.live.get(dice.below(view.live.len()))?;
                let other = view
                    .live
                    .iter()
                    .find(|(other, _)| other != pipeline)
                    .map_or_else(|| mismatched(identity), |(_, other)| other.clone());
                crossed.set(crossed.get() + 1);
                Some(ToCoordinator::Judged {
                    pipeline: *pipeline,
                    identity: other,
                    outcome: Ok(forged()),
                    charged: super::super::scheduling::forged_charge(),
                })
            }
        }
    })
}

pub(super) fn run_injected_duplicates_at_seeded_points_release_nothing_twice_and_change_nothing_durable()
 {
    let tasks = mixed();
    let mut seeds = Vec::new();
    let mut total = 0_usize;
    let mut total_crossed = 0_usize;
    for seed in scheduled_here(0..8, &[1]) {
        let reference = seeded_run(
            Shape::of(
                format!("interleaving-st05-reference-{seed}"),
                &tasks,
                two_reviewers(),
                holding(&tasks, &BETA_RETRIES),
            ),
            seed,
            Adverse::Seeded,
            None,
        );
        let crossed = std::rc::Rc::new(std::cell::Cell::new(0_usize));
        let injected = seeded_run(
            Shape::of(
                format!("interleaving-st05-injected-{seed}"),
                &tasks,
                two_reviewers(),
                holding(&tasks, &BETA_RETRIES),
            ),
            seed,
            Adverse::Seeded,
            Some(duplicating(std::rc::Rc::clone(&crossed))),
        );
        let SeededRun {
            wide: mut plain,
            released: plain_released,
            outcome: plain_outcome,
            ..
        } = reference;
        let SeededRun {
            wide: mut duplicated,
            released,
            points,
            injected: injections,
            outcome,
        } = injected;
        let plain_progress = plain_outcome.unwrap_or_else(|error| panic!("seed {seed}: {error}"));
        let progress = outcome.unwrap_or_else(|error| panic!("seed {seed}: {error}"));
        assert_eq!(
            outcome_of(&plain_progress),
            RunOutcome::Complete,
            "seed {seed}"
        );
        assert_eq!(outcome_of(&progress), RunOutcome::Complete, "seed {seed}");
        assert!(injections >= 3, "seed {seed}: only {injections} injections");
        total += injections;
        for pair in points.windows(2) {
            let [before, after] = pair else {
                continue;
            };
            let counted =
                (after.discarded + after.duplicates) - (before.discarded + before.duplicates);
            assert_eq!(
                usize::try_from(counted).expect("a small count"),
                after.injected - before.injected,
                "seed {seed}: each injected duplicate is discarded or counted as a \
                 duplicate, once, and nothing else moves the counts"
            );
        }
        assert_eq!(
            released, plain_released,
            "seed {seed}: the injections released nothing and reordered nothing"
        );
        assert_eq!(
            started_log(&duplicated),
            started_log(&plain),
            "seed {seed}: the same processes started, in the same order, on the same \
             workspaces, seeing the same log"
        );
        let run_id = run_id_of(&plain);
        let plain_log = serde_json::to_string(&canonical(&plain.env.durable_events(), &run_id))
            .expect("serializes");
        let run_id = run_id_of(&duplicated);
        let duplicated_log =
            serde_json::to_string(&canonical(&duplicated.env.durable_events(), &run_id))
                .expect("serializes");
        assert_eq!(
            duplicated_log, plain_log,
            "seed {seed}: no injected settlement reached the log"
        );
        let counts = |wide: &mut Wide| {
            let discarded = wide.run.discarded();
            let reservations = wide.run.broker_mut().reservations();
            let provisional = (
                reservations.taken(),
                reservations.converted(),
                reservations.cancelled(),
                reservations.duplicates(),
                reservations.balances(),
            );
            let ledger = wide.run.broker_mut().invocations();
            (
                (
                    ledger.registered(),
                    ledger.completed(),
                    ledger.cancelled(),
                    ledger.slots().granted(),
                    ledger.slots().released(),
                    ledger.balances(),
                ),
                provisional,
                (discarded, ledger.duplicates()),
            )
        };
        let (plain_ledger, plain_provisional, (plain_discarded, plain_duplicates)) =
            counts(&mut plain);
        let (ledger, provisional, (discarded, duplicates)) = counts(&mut duplicated);
        assert_eq!(
            ledger, plain_ledger,
            "seed {seed}: registrations, settlements and slot grants and releases are \
             the uninjected run's, each once"
        );
        assert_eq!(ledger.3, ledger.4, "seed {seed}: every pair released once");
        assert!(ledger.5, "seed {seed}: the invocation ledger balances");
        assert_eq!(
            provisional, plain_provisional,
            "seed {seed}: no provisional reservation was converted, cancelled or \
             released twice"
        );
        assert_eq!(provisional.3, 0, "seed {seed}");
        assert!(provisional.4, "seed {seed}");
        assert_eq!(
            usize::try_from((discarded + duplicates) - (plain_discarded + plain_duplicates))
                .expect("a small count"),
            injections,
            "seed {seed}: every injection is accounted for exactly once"
        );
        let refused_by_the_binding = duplicated
            .run
            .warnings()
            .iter()
            .filter(|warning| warning.starts_with("a completion for") && warning.contains(BINDING))
            .count();
        assert_eq!(
            refused_by_the_binding,
            crossed.get(),
            "seed {seed}: every completion injected for a live pipeline under another \
             identity was refused by the binding to that pipeline's identity, which an \
             injected completion meets before it is refused as injected: {:?}",
            duplicated.run.warnings()
        );
        total_crossed += crossed.get();
        seeds.push(serde_json::json!({
            "seed": seed,
            "injected": injections,
            "counted_as_ledger_duplicates": duplicates - plain_duplicates,
            "discarded": discarded - plain_discarded,
            "invocation_ledger": {
                "registered": ledger.0,
                "completed": ledger.1,
                "cancelled": ledger.2,
                "pairs_granted": ledger.3,
                "pairs_released": ledger.4,
            },
            "provisional": {
                "taken": provisional.0,
                "converted": provisional.1,
                "cancelled": provisional.2,
                "duplicates": provisional.3,
            },
            "canonical_log_sha256": digest(&duplicated_log),
        }));
    }
    assert!(
        total >= 5 * seeds.len(),
        "{total} injections over {} seeds",
        seeds.len()
    );
    assert!(
        total_crossed > 0,
        "a completion under another identity was injected in some seed"
    );
    export(
        "ledgers/invocation",
        &serde_json::json!({
            "ledger": "R4, the invocation ledger (every Runner process, gates included)",
            "from": "injected_duplicates_at_seeded_points_release_nothing_twice_and_change_nothing_durable",
            "seeds": seeds
                .iter()
                .map(|row| serde_json::json!({
                    "seed": row["seed"],
                    "registered": row["invocation_ledger"]["registered"],
                    "completed": row["invocation_ledger"]["completed"],
                    "cancelled": row["invocation_ledger"]["cancelled"],
                    "duplicates_counted": row["counted_as_ledger_duplicates"],
                    "balanced": true,
                }))
                .collect::<Vec<_>>(),
        }),
    );
    export(
        "ledgers/slot",
        &serde_json::json!({
            "ledger": "R3, the agent/pool slot table",
            "from": "injected_duplicates_at_seeded_points_release_nothing_twice_and_change_nothing_durable",
            "seeds": seeds
                .iter()
                .map(|row| serde_json::json!({
                    "seed": row["seed"],
                    "pairs_granted": row["invocation_ledger"]["pairs_granted"],
                    "pairs_released": row["invocation_ledger"]["pairs_released"],
                    "holders_at_end": 0,
                }))
                .collect::<Vec<_>>(),
        }),
    );
    export(
        "seam/ST-05",
        &serde_json::json!({
            "row": "ST-05",
            "plan": "alpha, beta, gamma independent; delta after alpha; beta retries; two \
                     reviewers per attempt and per verification",
            "width": 3,
            "rows_also_exercised": ["ST-01", "ST-02", "ST-06"],
            "injected": [
                "ST-02/ST-05: a duplicate end of an invocation already settled (reaches \
                 the ledger when its pipeline is live, else discarded)",
                "ST-05: an end of a running invocation from outside its pipeline",
                "ST-05: a snapshot end the pipeline does not hold",
                "ST-01: a stale completion, from a pipeline already retired with its own \
                 identity, or from one that never existed",
                "ST-02: a registration offered through the injector",
                "ST-06: a completion naming another live pipeline's identity, or a \
                 mismatched attempt or sequence"
            ],
            "seeds": seeds,
            "total_injected": total,
        }),
    );
}
