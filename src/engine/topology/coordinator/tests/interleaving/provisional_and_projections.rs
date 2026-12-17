#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::{BTreeMap, BTreeSet};

use super::super::*;
use super::tracing::{Killer, Trace, Tracing, ledger_problems};
use super::*;
use crate::topology::effects::{EffectSiteId, ObjectSite, RefSite, WorktreeSite};
use crate::topology::events::PreparedDisposition;

const STAGING: [EffectSiteId; 4] = [
    EffectSiteId::Worktree(WorktreeSite::WriteStagingIntent),
    EffectSiteId::Worktree(WorktreeSite::AddStaging),
    EffectSiteId::Ref(RefSite::PinPrepared),
    EffectSiteId::Object(ObjectSite::ProposalCherryPick),
];

fn provisional_problems(
    trace: &[Trace],
    width: usize,
) -> (Vec<String>, BTreeMap<&'static str, usize>) {
    let mut problems = Vec::new();
    let mut converted: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut last = (0_usize, 0_usize);
    let mut fast_open = false;
    let mut since_append: Vec<EffectSiteId> = Vec::new();
    for (index, entry) in trace.iter().enumerate() {
        match entry {
            Trace::Effect(site, phase) => {
                since_append.push(*site);
                if fast_open && STAGING.contains(site) {
                    problems.push(format!("{index}: {site}/{phase} inside a fast sequence"));
                }
                if fast_open
                    && *site == EffectSiteId::Ref(RefSite::CompareAndSwapIntegration)
                    && last.1 != 1
                {
                    problems.push(format!(
                        "{index}: the fast CAS {phase} without the merge holding: {last:?}"
                    ));
                }
            }
            Trace::Appended {
                kind,
                pipeline,
                merge,
                converts,
                fast,
            } => {
                let now = (*pipeline, *merge);
                if *pipeline > width || *merge > 1 {
                    problems.push(format!("{index}: `{kind}` leaves {now:?} held"));
                }
                if let Some(reservation) = converts {
                    *converted.entry(reservation).or_default() += 1;
                    let expected = if *reservation == "integration" {
                        (last.0 + 1, 1)
                    } else {
                        (last.0 + 1, last.1)
                    };
                    if now != expected || (*reservation == "integration" && last.1 != 0) {
                        problems.push(format!(
                            "{index}: `{kind}` converts a {reservation} reservation from \
                             {last:?} to {now:?}, not in one step to {expected:?}"
                        ));
                    }
                }
                if *fast {
                    if let Some(site) = since_append.iter().find(|site| STAGING.contains(site)) {
                        problems.push(format!(
                            "{index}: {site} between the fast selection and its \
                             merge_prepared"
                        ));
                    }
                    fast_open = true;
                }
                if *kind == "task_merged" {
                    if now != (last.0.saturating_sub(1), 0) || last.1 != 1 {
                        problems.push(format!(
                            "{index}: task_merged moves {last:?} to {now:?}, not both \
                             holdings released at once"
                        ));
                    }
                    fast_open = false;
                }
                last = now;
                since_append.clear();
            }
        }
    }
    (problems, converted)
}

pub(super) fn run_every_provisional_reservation_converts_at_its_first_append_under_seeded_permutations()
 {
    let tasks = mixed();
    let mut seeds = Vec::new();
    let mut provisional_rows = Vec::new();
    let mut entitlement_rows = Vec::new();
    let mut in_flight = 0_usize;
    for seed in scheduled_here(0..8, &[0]) {
        let mut wide = Wide::started_with(
            &format!("interleaving-st13-{seed}"),
            &tasks,
            3,
            two_reviewers(),
            holding(&tasks, &BETA_RETRIES),
        );
        {
            let reservations = wide.run.broker_mut().reservations();
            assert!(
                reservations.is_empty() && reservations.taken() == 0,
                "seed {seed}: the provisional ledger is empty at process start"
            );
        }
        let double = std::sync::Arc::clone(&wide.env.runner);
        let mut interleaver = Interleaver::new(&double, seed, Adverse::Seeded);
        let mut hooks = Tracing::over(&wide.env, Killer::default());
        let traced = hooks.traced.clone();
        let pipelines = wide.env.pipelines();
        let progress = wide
            .run
            .run_concurrently(
                &wide.env.seams(),
                &pipelines,
                &mut hooks,
                Some(&mut interleaver),
            )
            .unwrap_or_else(|error| panic!("seed {seed}: {error}"));
        assert_eq!(outcome_of(&progress), RunOutcome::Complete, "seed {seed}");
        let points = std::mem::take(&mut interleaver.points);
        drop(interleaver);
        let durable = wide.env.durable_events();
        for (length, live) in &hooks.states {
            let prefix = durable.get(..*length).expect("a prefix of the durable log");
            let replayed = TopologyFold::replay(wide.env.inputs.clone(), prefix)
                .expect("every prefix replays");
            assert_eq!(
                replayed.state(),
                live.as_ref(),
                "seed {seed}: ST-10 — after append {length} the live fold and the replay of \
                 the prefix differ"
            );
        }
        for (index, point) in points.iter().enumerate() {
            assert_eq!(
                (point.provisional, point.peak <= 1),
                (0, true),
                "seed {seed}, point {index}: a reservation is converted or cancelled \
                 within the coordinator step that took it"
            );
        }
        let trace = traced.entries();
        let (problems, converted) = provisional_problems(&trace, 3);
        assert!(problems.is_empty(), "seed {seed}: {problems:#?}");
        let events = wide.env.durable_events();
        let fast = events
            .iter()
            .filter(|event| {
                matches!(&event.body, TopologyEventBody::MergePrepared { data }
                    if data.disposition == PreparedDisposition::Fast)
            })
            .count();
        assert!(fast >= 1, "seed {seed}: a fast integration ran");
        assert!(
            count(&events, "merge_verification_started") >= 1,
            "seed {seed}: a stale integration ran"
        );
        let appended: usize = converted.values().sum();
        let ledgers = std::mem::take(&mut hooks.ledgers);
        assert_eq!(
            ledgers.iter().map(|at| at.appended).collect::<Vec<_>>(),
            hooks
                .states
                .iter()
                .map(|(length, _)| *length)
                .collect::<Vec<_>>(),
            "seed {seed}: the broker's ledgers are read after every append the fold is"
        );
        let accounting = ledger_problems(&ledgers);
        assert!(accounting.is_empty(), "seed {seed}: {accounting:#?}");
        assert_eq!(
            ledgers.iter().filter(|at| at.outstanding > 0).count(),
            appended,
            "seed {seed}: each first append finds its own reservation still held, and no \
             other append finds one"
        );
        in_flight += ledgers
            .iter()
            .filter(|at| at.released > 0 && !at.holders.is_empty())
            .count();
        let reservations = wide.run.broker_mut().reservations();
        assert_eq!(
            (
                usize::try_from(reservations.converted()).expect("a small count"),
                reservations.cancelled(),
                reservations.duplicates(),
            ),
            (appended, 0, 0),
            "seed {seed}: one conversion per first append ({converted:?}), none \
             cancelled or duplicated"
        );
        assert_eq!(
            reservations.taken(),
            reservations.converted() + reservations.cancelled(),
            "seed {seed}"
        );
        assert!(
            reservations.balances() && reservations.is_empty(),
            "seed {seed}: the provisional ledger balances at process end"
        );
        assert_eq!(reservations.peak(), 1, "seed {seed}");
        provisional_rows.push(serde_json::json!({
            "seed": seed,
            "taken": reservations.taken(),
            "converted": reservations.converted(),
            "cancelled": reservations.cancelled(),
            "duplicates": reservations.duplicates(),
            "peak_outstanding": reservations.peak(),
            "outstanding_at_end": reservations.outstanding(),
            "converted_by_kind": converted,
            "outstanding_at_every_quiescent_point": points
                .iter()
                .map(|point| point.provisional)
                .max(),
        }));
        entitlement_rows.push(serde_json::json!({
            "seed": seed,
            "max_parallel": 3,
            "per_append": trace
                .iter()
                .filter_map(|entry| match entry {
                    Trace::Appended {
                        kind,
                        pipeline,
                        merge,
                        ..
                    } => Some(serde_json::json!([kind, pipeline, merge])),
                    Trace::Effect(..) => None,
                })
                .collect::<Vec<_>>(),
        }));
        seeds.push(serde_json::json!({
            "seed": seed,
            "live_fold_equals_replay_after_every_append": hooks.states.len(),
            "appends": trace.iter().filter(|entry| matches!(entry, Trace::Appended { .. })).count(),
            "converted_at_first_append": converted,
            "fast_integrations": fast,
            "quiescent_points": points.len(),
            "peak_outstanding": 1,
        }));
    }
    assert!(
        in_flight > 0,
        "some append found a pair held after another had been released"
    );
    export(
        "ledgers/provisional",
        &serde_json::json!({
            "ledger": "R13, the provisional-reservation ledger",
            "from": "every_provisional_reservation_converts_at_its_first_append_under_seeded_permutations",
            "empty_at_process_start": true,
            "seeds": provisional_rows,
        }),
    );
    export(
        "ledgers/entitlement",
        &serde_json::json!({
            "ledger": "R1/R2, the fold-derived pipeline and merge entitlements, read after \
                       every append as [kind, pipeline held, merge held]",
            "from": "every_provisional_reservation_converts_at_its_first_append_under_seeded_permutations",
            "seeds": entitlement_rows,
        }),
    );
    export(
        "seam/ST-13",
        &serde_json::json!({
            "row": "ST-13",
            "plan": "alpha, beta, gamma independent; delta after alpha; beta retries; two \
                     reviewers per attempt and per verification",
            "width": 3,
            "checked": [
                "at every append: the fold-derived holdings within max_parallel and one \
                 merge; each first append (task_dispatched, a retry's attempt_started, \
                 merge_verification_started, merge_prepared(fast)) moves the derived \
                 holdings by exactly its reservation's entitlements in one step",
                "the fast path: no staging effect between the selection and \
                 merge_prepared(fast); the merge held at the CAS's PreCAS and PostCAS; \
                 both holdings released at once at task_merged",
                "at every quiescent point: no provisional reservation outstanding",
                "at process start: the ledger empty; at process end: taken == converted, \
                 converted == first appends, none cancelled or duplicated, balanced"
            ],
            "seeds": seeds,
        }),
    );
}

pub(super) fn run_a_chain_projects_at_width_three_as_at_width_one_under_every_seed() {
    let tasks = [
        WideTask::independent("alpha"),
        WideTask::after("beta", &["alpha"]),
        WideTask::after("gamma", &["beta"]),
    ];
    let mut narrow = Wide::started("interleaving-chain-width-one", &tasks, 1);
    let mut hooks = narrow.env.hooks();
    let seams = narrow.env.seams();
    let mut steps = 0_u32;
    loop {
        steps += 1;
        assert!(steps < 200, "the width-1 loop did not finish");
        if let Progress::Finished { outcome, .. } =
            narrow.run.step(&seams, &mut hooks).expect("a step")
        {
            assert_eq!(outcome, RunOutcome::Complete);
            break;
        }
    }
    let run_id = run_id_of(&narrow);
    let one = serde_json::to_string(&canonical(&narrow.env.durable_events(), &run_id))
        .expect("serializes");
    let one_tree = final_tree(&narrow);
    let mut seeds = Vec::new();
    for seed in scheduled_here(0..8, &[0]) {
        let run = seeded_run(
            Shape::of(
                format!("interleaving-chain-{seed}"),
                &tasks,
                WidePlans::default(),
                holding(&tasks, &[]),
            ),
            seed,
            Adverse::Seeded,
            None,
        );
        let progress = run
            .outcome
            .unwrap_or_else(|error| panic!("seed {seed}: {error}"));
        assert_eq!(outcome_of(&progress), RunOutcome::Complete, "seed {seed}");
        let run_id = run_id_of(&run.wide);
        let three = serde_json::to_string(&canonical(&run.wide.env.durable_events(), &run_id))
            .expect("serializes");
        assert_eq!(
            three, one,
            "seed {seed}: the chain's canonical projection at width 3 is byte-identical \
             to width 1's"
        );
        let tree = final_tree(&run.wide);
        assert_eq!(tree, one_tree, "seed {seed}");
        seeds.push(serde_json::json!({
            "seed": seed,
            "canonical_projection_sha256": digest(&three),
            "final_tree": tree,
        }));
    }
    export(
        "projection/chain",
        &serde_json::json!({
            "plan": "alpha; beta after alpha; gamma after beta",
            "rule": "ST-08: for a chain-dependency plan the canonical projections at \
                     max_parallel = 3 and 1 are byte-identical",
            "width_one": {
                "canonical_projection_sha256": digest(&one),
                "final_tree": one_tree,
            },
            "width_three_seeds": seeds,
            "equal": true,
        }),
    );
}

pub(super) fn run_independent_tasks_project_identically_per_key_under_every_seed_and_report_it() {
    let tasks = three();
    let mut reference: Option<(BTreeMap<u64, Vec<String>>, String)> = None;
    let mut seeds = Vec::new();
    for seed in scheduled_here(0..16, &[0, 1]) {
        let run = seeded_run(
            Shape::of(
                format!("interleaving-st08-{seed}"),
                &tasks,
                two_reviewers(),
                holding(&tasks, &[]),
            ),
            seed ^ 0x0008_5EED,
            Adverse::Seeded,
            None,
        );
        let progress = run
            .outcome
            .unwrap_or_else(|error| panic!("seed {seed}: {error}"));
        assert_eq!(outcome_of(&progress), RunOutcome::Complete, "seed {seed}");
        let events = run.wide.env.durable_events();
        let kinds = kinds_of(&events);
        assert!(
            position(&kinds, "task_dispatched", 2) < position(&kinds, "candidate_prepared", 0),
            "seed {seed}: every independent task dispatched before any completion: \
             {kinds:?}"
        );
        let bases: BTreeSet<String> = dispatched_bases(&events).into_values().collect();
        assert_eq!(
            bases.len(),
            1,
            "seed {seed}: one base for the independent tasks"
        );
        let created: Vec<u32> = events
            .iter()
            .filter_map(|event| match &event.body {
                TopologyEventBody::TaskCandidateCreated { data } => Some(data.candidate.key.0),
                _ => None,
            })
            .collect();
        let integrated: Vec<u32> = events
            .iter()
            .filter_map(|event| match &event.body {
                TopologyEventBody::MergePrepared { data } => Some(data.key.0),
                _ => None,
            })
            .collect();
        assert_eq!(
            integrated, created,
            "seed {seed}: ST-03 — the queue integrated in task_candidate_created order"
        );
        let run_id = run_id_of(&run.wide);
        let keyed = attempt_level(&events, &run_id);
        let problems = attempt_level_problems(&keyed, &[0, 1, 2]);
        assert!(problems.is_empty(), "seed {seed}: {problems:#?}");
        let tree = final_tree(&run.wide);
        let per_key: BTreeMap<String, String> = keyed
            .iter()
            .map(|(key, values)| (key.to_string(), digest(&values.join("\n"))))
            .collect();
        seeds.push(serde_json::json!({
            "seed": seed ^ 0x0008_5EED,
            "per_key_projection_sha256": per_key,
            "final_tree": tree,
            "integration_order": integrated,
        }));
        let observed = (keyed, tree);
        match &reference {
            None => reference = Some(observed),
            Some(expected) => assert_eq!(
                &observed, expected,
                "seed {seed}: a key's projection or the final tree differs from the first \
                 seed's"
            ),
        }
    }
    export(
        "projection/independent",
        &serde_json::json!({
            "plan": "alpha, beta, gamma independent; two reviewers per attempt and per \
                     verification",
            "rule": "ST-08: every independent task dispatched before any completion \
                     (equal bases); per key, the already-defined projection fields (the \
                     attempt-level events task_dispatched, attempt_started, \
                     attempt_finished, candidate_prepared, task_candidate_created) and the \
                     final integration tree OID equal under every seeded permutation",
            "seeds": seeds,
            "equal": true,
        }),
    );
}
