#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::{BTreeMap, BTreeSet};

use super::super::*;
use super::*;
use crate::engine::topology::identity::is_slotted;
use crate::engine::topology::scaffold::{AGENT, REVIEW_AGENT, Ran, SlotLimitsOf};

fn agent_of(ran: &[Ran], invocation: &InvocationId) -> Option<String> {
    ran.iter()
        .rev()
        .find(|entry| entry.invocation == *invocation)
        .and_then(|entry| entry.agent.as_ref().map(|agent| agent.as_str().to_owned()))
}

fn pool_of(plans: &WidePlans, agent: &str) -> Option<String> {
    plans
        .pools
        .iter()
        .find(|(named, _)| *named == agent)
        .map_or_else(|| plans.pool.clone(), |(_, pool)| pool.clone())
}

pub(super) fn held_over_limits(
    points: &[Point],
    ran: &[Ran],
    plans: &WidePlans,
    per_agent: usize,
    per_pool: usize,
) -> Vec<String> {
    let mut over = Vec::new();
    for (index, point) in points.iter().enumerate() {
        let mut agents: BTreeMap<String, usize> = BTreeMap::new();
        let mut pools: BTreeMap<String, usize> = BTreeMap::new();
        for held in point.invoking.iter().filter(|held| is_slotted(held)) {
            let agent = agent_of(ran, held).unwrap_or_default();
            if let Some(pool) = pool_of(plans, &agent) {
                *pools.entry(pool).or_default() += 1;
            }
            *agents.entry(agent).or_default() += 1;
        }
        for (agent, held) in &agents {
            if *held > per_agent {
                over.push(format!("point {index}: {held} processes of `{agent}` held"));
            }
        }
        for (pool, held) in &pools {
            if *held > per_pool {
                over.push(format!(
                    "point {index}: {held} processes in pool `{pool}` held"
                ));
            }
        }
    }
    over
}

fn most_held_of(points: &[Point], ran: &[Ran], agent: &str) -> usize {
    points
        .iter()
        .map(|point| {
            point
                .invoking
                .iter()
                .filter(|held| is_slotted(held) && agent_of(ran, held).as_deref() == Some(agent))
                .count()
        })
        .max()
        .unwrap_or(0)
}

fn both_held(points: &[Point], ran: &[Ran], first: &str, second: &str) -> bool {
    points.iter().any(|point| {
        let agents: BTreeSet<String> = point
            .invoking
            .iter()
            .filter(|held| is_slotted(held))
            .filter_map(|held| agent_of(ran, held))
            .collect();
        agents.contains(first) && agents.contains(second)
    })
}

pub(super) fn run_runtime_pool_same_agent_and_pool_with_opposing_limits_serialize_on_the_binding_limit()
 {
    let tasks = three();
    let mut rows = Vec::new();
    for (per_agent, per_pool, binding, widest) in
        [(1, 2, "agent", 1), (2, 1, "pool", 1), (2, 2, "neither", 2)]
    {
        for seed in scheduled_here(0..3, &[0]) {
            let plans = WidePlans {
                pool: Some("pool-p".to_owned()),
                ..WidePlans::default()
            };
            let judge = WidePlans {
                pool: Some("pool-p".to_owned()),
                ..WidePlans::default()
            };
            let run = seeded_run(
                Shape::of(
                    format!("interleaving-pool-opposing-{binding}-{seed}"),
                    &tasks,
                    plans,
                    holding(&tasks, &[]),
                )
                .limited(SlotLimitsOf::Exactly(per_agent, per_pool)),
                seed,
                Adverse::Seeded,
                None,
            );
            let what = format!("({per_agent}, {per_pool}) seed {seed}");
            let progress = run
                .outcome
                .unwrap_or_else(|error| panic!("{what}: {error}"));
            assert_eq!(outcome_of(&progress), RunOutcome::Complete, "{what}");
            let ran = run.wide.env.runner.ran();
            let over = held_over_limits(
                &run.points,
                &ran,
                &judge,
                usize::try_from(per_agent).expect("small"),
                usize::try_from(per_pool).expect("small"),
            );
            assert!(over.is_empty(), "{what}: {over:#?}");
            let most = most_held_of(&run.points, &ran, AGENT);
            assert_eq!(
                most, widest,
                "{what}: the {binding} limit binds: at most {widest} process(es) of \
                 `{AGENT}` in `pool-p` ran at once"
            );
            rows.push(serde_json::json!({
                "per_agent": per_agent,
                "per_pool": per_pool,
                "binding": binding,
                "seed": seed,
                "most_held_at_once": most,
            }));
        }
    }
    export(
        "seam/runtime-pool",
        &serde_json::json!({
            "test": "same agent and pool with opposing limits serialize on the binding limit",
            "through": "the coordinator on its Tokio blocking pool at width 3, the \
                        scheduler observing the processes held at every quiescent point",
            "rows": rows,
        }),
    );
}

pub(super) fn run_runtime_pool_two_agents_with_their_own_pools_run_in_parallel() {
    let tasks = three();
    let own = || WidePlans {
        pools: vec![
            (AGENT, Some("pool-claude".to_owned())),
            (REVIEW_AGENT, Some("pool-copilot".to_owned())),
        ],
        ..two_reviewers()
    };
    let mut rows = Vec::new();
    for seed in scheduled_here(0..4, &[0]) {
        let run = seeded_run(
            Shape::of(
                format!("interleaving-pool-own-{seed}"),
                &tasks,
                own(),
                holding(&tasks, &[]),
            )
            .limited(SlotLimitsOf::Exactly(1, 1)),
            seed,
            Adverse::Seeded,
            None,
        );
        let progress = run
            .outcome
            .unwrap_or_else(|error| panic!("seed {seed}: {error}"));
        assert_eq!(outcome_of(&progress), RunOutcome::Complete, "seed {seed}");
        let ran = run.wide.env.runner.ran();
        let over = held_over_limits(&run.points, &ran, &own(), 1, 1);
        assert!(over.is_empty(), "seed {seed}: {over:#?}");
        assert!(
            both_held(&run.points, &ran, AGENT, REVIEW_AGENT),
            "seed {seed}: a `{AGENT}` process and a `{REVIEW_AGENT}` process ran at once, \
             each in its own pool at one slot per agent and per pool"
        );
        rows.push(serde_json::json!({
            "seed": seed,
            "both_agents_held_at_once": true,
            "most_held": {
                AGENT: most_held_of(&run.points, &ran, AGENT),
                REVIEW_AGENT: most_held_of(&run.points, &ran, REVIEW_AGENT),
            },
        }));
    }
    export(
        "seam/runtime-pool",
        &serde_json::json!({
            "test": "two agents with their own pools run in parallel",
            "limits": {"per_agent": 1, "per_pool": 1},
            "rows": rows,
        }),
    );
}

pub(super) fn run_runtime_pool_an_agent_without_a_pool_takes_its_agent_slot_only() {
    let tasks = three();
    let mut rows = Vec::new();
    for (claude_pool, widest) in [(None, 2), (Some("pool-claude"), 1)] {
        let plans = || WidePlans {
            pools: vec![
                (AGENT, claude_pool.map(str::to_owned)),
                (REVIEW_AGENT, Some("pool-copilot".to_owned())),
            ],
            ..two_reviewers()
        };
        for seed in scheduled_here(0..3, &[0]) {
            let run = seeded_run(
                Shape::of(
                    format!(
                        "interleaving-pool-unpooled-{}-{seed}",
                        claude_pool.unwrap_or("none")
                    ),
                    &tasks,
                    plans(),
                    holding(&tasks, &[]),
                )
                .limited(SlotLimitsOf::Exactly(2, 1)),
                seed,
                Adverse::Seeded,
                None,
            );
            let what = format!("`{AGENT}` pool {claude_pool:?} seed {seed}");
            let progress = run
                .outcome
                .unwrap_or_else(|error| panic!("{what}: {error}"));
            assert_eq!(outcome_of(&progress), RunOutcome::Complete, "{what}");
            let ran = run.wide.env.runner.ran();
            let over = held_over_limits(&run.points, &ran, &plans(), 2, 1);
            assert!(over.is_empty(), "{what}: {over:#?}");
            assert_eq!(
                most_held_of(&run.points, &ran, AGENT),
                widest,
                "{what}: at two slots per agent and one per pool, `{AGENT}` ran {widest} \
                 at once"
            );
            assert!(
                most_held_of(&run.points, &ran, REVIEW_AGENT) <= 1,
                "{what}: the pooled agent never exceeded its pool's one slot"
            );
            let recorded: BTreeSet<Option<String>> = run
                .wide
                .env
                .durable_events()
                .iter()
                .filter_map(|event| match &event.body {
                    TopologyEventBody::AttemptStarted { data } => Some(data.pool.clone()),
                    _ => None,
                })
                .collect();
            assert_eq!(
                recorded,
                BTreeSet::from([claude_pool.map(str::to_owned)]),
                "{what}: every attempt_started records the worker's pool"
            );
            rows.push(serde_json::json!({
                "agent_pool": claude_pool,
                "seed": seed,
                "most_held_of_the_agent": widest,
            }));
        }
    }
    export(
        "seam/runtime-pool",
        &serde_json::json!({
            "test": "an agent without a pool takes its agent slot only",
            "limits": {"per_agent": 2, "per_pool": 1},
            "rows": rows,
        }),
    );
}

pub(super) fn run_runtime_pool_gate_invocations_register_without_slots_while_every_slot_is_held() {
    let tasks = three();
    let mut several = false;
    let mut rows = Vec::new();
    for seed in scheduled_here(0..4, &[1]) {
        let plans = WidePlans {
            pool: Some("pool-p".to_owned()),
            ..WidePlans::default()
        };
        let mut run = seeded_run(
            Shape::of(
                format!("interleaving-pool-gates-{seed}"),
                &tasks,
                plans,
                holding(&tasks, &[]),
            )
            .limited(SlotLimitsOf::Exactly(1, 1)),
            seed,
            Adverse::Seeded,
            None,
        );
        let progress = run
            .outcome
            .as_ref()
            .unwrap_or_else(|error| panic!("seed {seed}: {error}"));
        assert_eq!(outcome_of(progress), RunOutcome::Complete, "seed {seed}");
        let gates_beside_the_slot: Vec<usize> = run
            .points
            .iter()
            .filter(|point| point.invoking.iter().any(is_slotted))
            .map(|point| {
                point
                    .invoking
                    .iter()
                    .filter(|held| !is_slotted(held))
                    .count()
            })
            .collect();
        assert!(
            gates_beside_the_slot.iter().any(|gates| *gates >= 1),
            "seed {seed}: a gate ran while the one agent slot was held"
        );
        several |= gates_beside_the_slot.iter().any(|gates| *gates >= 2);
        let ran = run.wide.env.runner.ran();
        let slotted = ran
            .iter()
            .filter(|entry| is_slotted(&entry.invocation))
            .count();
        let gates = ran.len() - slotted;
        let ledger = run.wide.run.broker_mut().invocations();
        assert_eq!(
            (
                ledger.registered(),
                usize::try_from(ledger.slots().granted()).expect("a small count"),
                usize::try_from(ledger.slots().released()).expect("a small count"),
            ),
            (ran.len(), slotted, slotted),
            "seed {seed}: every process registered; only the agent processes took and \
             released a pair, the {gates} gates none"
        );
        assert!(ledger.balances(), "seed {seed}");
        rows.push(serde_json::json!({
            "seed": seed,
            "registered": ran.len(),
            "gates": gates,
            "pairs": slotted,
            "most_gates_beside_a_held_slot": gates_beside_the_slot.iter().max(),
        }));
    }
    assert!(
        several,
        "two gates ran at once beside a held slot in some seed"
    );
    export(
        "seam/runtime-pool",
        &serde_json::json!({
            "test": "gate invocations register without slots while every slot is held",
            "limits": {"per_agent": 1, "per_pool": 1},
            "rows": rows,
        }),
    );
}

pub(super) fn run_runtime_pool_agent_probes_take_and_release_their_pair_at_preflight_before_admission()
 {
    let tasks = three();
    let wide = Wide::durable(
        "interleaving-pool-probes",
        &tasks,
        3,
        WidePlans::default(),
        holding(&tasks, &[]),
    );
    let agents = wide
        .run
        .fold()
        .started()
        .expect("started")
        .probed_agents
        .clone();
    let Wide { run, env } = wide;
    drop(run);
    let probes = RecordingRunner::new();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::probing();
    let preflight = crate::engine::topology::preflight::RunPreflight::new(
        &probes,
        &adapters,
        crate::gates::ShellKind::native(),
        &env.fixture.base,
        agents.clone(),
    );
    let runtime = crate::runner::container::FakeRuntime::new(
        crate::runner::container::runtime::ContainerTrace::default(),
    );
    let liveness = crate::runner::container::FakeOwnerLiveness::new();
    let mut hooks = env.hooks();
    let (_, mut resumed) = env
        .try_resume_over(
            "inc-2",
            holding(&tasks, &[]),
            crate::engine::topology::select::Ceiling::unlimited(),
            &crate::engine::topology::scaffold::ResumingOver {
                runtime: &runtime,
                liveness: &liveness,
                preflight: &preflight,
                awaits_release: true,
            },
            &mut hooks,
        )
        .unwrap_or_else(|failed| panic!("the resume certifies: {}", failed.0));
    let probed: Vec<(InvocationId, Option<String>)> = probes
        .ran()
        .into_iter()
        .map(|ran| {
            (
                ran.invocation,
                ran.agent.map(|agent| agent.as_str().to_owned()),
            )
        })
        .collect();
    let mut expected = vec![(
        crate::engine::topology::identity::PreflightIdentities::shell(0).expect("the shell probe"),
        None,
    )];
    for agent in &agents {
        expected.push((
            crate::engine::topology::identity::PreflightIdentities::agent(agent, 0)
                .expect("an agent probe"),
            Some(agent.clone()),
        ));
    }
    assert_eq!(
        probed, expected,
        "the pre-flight ran the shell probe, then one probe per recorded agent, each \
         under its own probe-role InvocationId"
    );
    assert!(
        probes
            .endings()
            .iter()
            .all(|(_, ending)| *ending == crate::engine::topology::scaffold::Ending::Completed),
        "every probe ended"
    );
    assert_eq!(
        preflight.settlements(),
        (expected.len(), 0),
        "each probe's registration was settled once, as completed, releasing the agent \
         probes' pairs"
    );
    assert!(
        preflight.ledgers_balance() && preflight.running().is_empty(),
        "the pre-flight's ledger balances before admission"
    );
    broker_is_empty(&mut resumed.run).expect("the coordinator's broker starts empty");
    let double = std::sync::Arc::clone(&resumed.env.runner);
    let mut interleaver = Interleaver::new(&double, 5, Adverse::Seeded);
    let mut hooks = resumed.env.hooks();
    let pipelines = resumed.env.pipelines_limited(SlotLimitsOf::Exactly(1, 1));
    let progress = resumed
        .run
        .run_concurrently(
            &resumed.env.seams(),
            &pipelines,
            &mut hooks,
            Some(&mut interleaver),
        )
        .expect("the resumed width-3 run completes");
    drop(interleaver);
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);
    assert!(resumed.run.invocations_balance());
    export(
        "seam/runtime-pool",
        &serde_json::json!({
            "test": "agent probes take and release their pair at pre-flight; the shell \
                     probe registers without one",
            "through": "the frozen recovery order's pre-flight (RunPreflight over the \
                        test double), then the coordinator at width 3 on its Tokio pool",
            "probes": probed
                .iter()
                .map(|(invocation, agent)| serde_json::json!({
                    "invocation": invocation.render(),
                    "agent": agent,
                    "slotted": is_slotted(invocation),
                }))
                .collect::<Vec<_>>(),
            "preflight_settlements": {"completed": expected.len(), "cancelled": 0},
            "broker_empty_at_coordinator_start": true,
        }),
    );
}

pub(super) fn run_seeded_contained_runs_never_reuse_a_container_name_intent_or_view() {
    let tasks = three();
    let mut seeds = Vec::new();
    for seed in scheduled_here(0..3, &[0]) {
        let mut wide = Wide::durable_contained(
            &format!("interleaving-contained-{seed}"),
            &tasks,
            3,
            WidePlans::default(),
            holding(&tasks, &[]),
            INC_A,
        );
        let host = crate::engine::topology::scaffold::container_host();
        let contained = wide.env.contained(&host, INC_A);
        let double = std::sync::Arc::clone(&wide.env.runner);
        let root = wide.env.fixture.private.clone();
        let identity = wide.env.identity(INC_A);
        let mut inventory: Vec<InventoryAt> = Vec::new();
        let mut interleaver = Interleaver::new(&double, seed, Adverse::Seeded).watching(Box::new(
            |view: &Quiescent<'_>| {
                let mut expected: Vec<String> = view
                    .invoking
                    .iter()
                    .map(|invocation| {
                        crate::runner::container::container_name_for(
                            &identity.repo_key,
                            &identity.run_id,
                            &identity.incarnation,
                            invocation,
                        )
                    })
                    .collect();
                expected.sort();
                inventory.push((
                    expected,
                    running_in(&host),
                    intents_under(&root),
                    views_under(&root),
                ));
            },
        ));
        let mut hooks = wide.env.hooks();
        let pipelines = wide.env.pipelines_over(contained.clone());
        let progress = wide
            .run
            .run_concurrently(
                &wide.env.seams_over(&*contained),
                &pipelines,
                &mut hooks,
                Some(&mut interleaver),
            )
            .unwrap_or_else(|error| panic!("seed {seed}: {error}"));
        drop(interleaver);
        assert_eq!(outcome_of(&progress), RunOutcome::Complete, "seed {seed}");
        for (expected, running, intents, views) in &inventory {
            assert_eq!(
                (running, intents, views),
                (expected, expected, expected),
                "seed {seed}: at every quiescent point the containers running, the \
                 intents and the views are exactly those of the invocations inside the \
                 runner, one each"
            );
        }
        let journal = host.journal();
        let mut created: Vec<&str> = journal
            .iter()
            .filter(|entry| entry.op == crate::runner::container::runtime::RuntimeOp::Create)
            .map(|entry| entry.target.as_str())
            .collect();
        let mut removed: Vec<&str> = journal
            .iter()
            .filter(|entry| entry.op == crate::runner::container::runtime::RuntimeOp::Remove)
            .map(|entry| entry.target.as_str())
            .collect();
        let total = created.len();
        created.sort_unstable();
        created.dedup();
        removed.sort_unstable();
        assert_eq!(
            created.len(),
            total,
            "seed {seed}: no container name created twice"
        );
        assert_eq!(created, removed, "seed {seed}: each container removed once");
        let ran: Vec<InvocationId> = double
            .ran()
            .iter()
            .map(|ran| ran.invocation.clone())
            .collect();
        assert_eq!(
            created,
            container_names_of(&wide, INC_A, &ran),
            "seed {seed}: each container is its own invocation's"
        );
        assert!(
            host.container_names().is_empty()
                && intents_under(&root).is_empty()
                && views_under(&root).is_empty(),
            "seed {seed}: nothing left"
        );
        assert!(wide.run.invocations_balance(), "seed {seed}");
        seeds.push(serde_json::json!({
            "seed": seed,
            "containers": total,
            "quiescent_points": inventory.len(),
            "widest": inventory.iter().map(|(expected, ..)| expected.len()).max(),
        }));
    }
    export(
        "ledgers/container",
        &serde_json::json!({
            "rows": ["ST-04 (container names, intent paths)", "R19", "R26"],
            "width": 3,
            "seeds": seeds,
            "checked": [
                "at every quiescent point: running containers == intents == views == the \
                 invocations inside the runner, by name",
                "no container name created twice; each removed once; each its own \
                 invocation's; nothing left at the end"
            ],
        }),
    );
}
