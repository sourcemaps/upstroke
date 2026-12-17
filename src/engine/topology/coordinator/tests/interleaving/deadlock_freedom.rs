#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;
use super::runtime_pools_and_containers::held_over_limits;
use super::tracing::{Killer, Tracing, ledger_problems};
use super::*;
use crate::engine::topology::identity::is_slotted;
use crate::engine::topology::scaffold::{AGENT, REVIEW_AGENT, SlotLimitsOf, exited};
use crate::runner::ExecutionRole;
use crate::runner::invocation::SequenceRole;

fn reasking(tasks: &[WideTask], failing: &[(u32, u32)]) -> RecordingRunner {
    let base = wide_responder(tasks, failing);
    let runner = RecordingRunner::new().answering(Box::new(
        move |request: &crate::runner::RunnerRequest| {
            let first_pass = matches!(
                request.invocation,
                InvocationId::Attempt {
                    role: AttemptRole::ReviewPass(_),
                    ..
                } | InvocationId::Sequence {
                    role: SequenceRole::ReviewPass(_),
                    ..
                }
            );
            if matches!(request.role, ExecutionRole::Review) && first_pass {
                return Ok(exited(0, "the reviewer answered in prose\n".to_owned()));
            }
            base(request)
        },
    ));
    runner.hold();
    runner
}

struct Limited {
    name: &'static str,
    pool: Option<String>,
    pools: Vec<(&'static str, Option<String>)>,
    reasks: bool,
}

fn reduced() -> Vec<Limited> {
    vec![
        Limited {
            name: "two agents sharing one pool",
            pool: Some("shared-pool".to_owned()),
            pools: Vec::new(),
            reasks: true,
        },
        Limited {
            name: "each agent in its own pool",
            pool: None,
            pools: vec![
                (AGENT, Some("pool-claude".to_owned())),
                (REVIEW_AGENT, Some("pool-copilot".to_owned())),
            ],
            reasks: true,
        },
        Limited {
            name: "agents without pools",
            pool: None,
            pools: Vec::new(),
            reasks: false,
        },
        Limited {
            name: "an agent without a pool beside a pooled one",
            pool: None,
            pools: vec![
                (AGENT, None),
                (REVIEW_AGENT, Some("pool-copilot".to_owned())),
            ],
            reasks: false,
        },
    ]
}

pub(super) fn run_reduced_limits_and_adverse_completion_orders_reach_run_finished_within_the_step_bound()
 {
    let orders = [
        (Adverse::Seeded, 0xDEAD_0001_u64),
        (Adverse::Seeded, 0xDEAD_0002),
        (Adverse::Newest, 0),
        (Adverse::Oldest, 0),
        (Adverse::AgentsLast, 0),
    ];
    let configurations = reduced();
    let on_windows: [u64; 4] = [0, 2, 3, 4];
    assert_eq!(
        configurations.len(),
        on_windows.len(),
        "one order per configuration on Windows"
    );
    let mut runs = Vec::new();
    let mut beside = 0_usize;
    let mut waited = 0_usize;
    for (limited, windows) in configurations.into_iter().zip(on_windows) {
        let positions = scheduled_here(0..5, &[windows]);
        for (position, (order, seed)) in (0_u64..).zip(orders) {
            if !positions.contains(&position) {
                continue;
            }
            let index = runs.len();
            let limits = Limited {
                name: limited.name,
                pool: limited.pool.clone(),
                pools: limited.pools.clone(),
                reasks: limited.reasks,
            };
            let (sent, received) = std::sync::mpsc::channel();
            bounded("a reduced-limit run", move || {
                let _ = sent.send(reduced_limit_run(index, &limits, order, seed));
            });
            let (row, verifying_beside_attempts, waited_at_an_append) =
                received.recv().expect("the bounded run reported its row");
            beside += usize::from(verifying_beside_attempts);
            waited += usize::from(waited_at_an_append);
            runs.push(row);
        }
    }
    assert!(
        beside > 0,
        "a verification ran beside attempts in at least one run"
    );
    assert!(
        waited > 0,
        "a request waited for its pair at some append in at least one run"
    );
    export(
        "seam/deadlock-freedom",
        &serde_json::json!({
            "rule": "deadlock-freedom under adverse completion orders and reduced limits: \
                     every run reaches run_finished within the step bound; no pair over a \
                     limit at any quiescent point",
            "plan": "alpha, beta, gamma independent; delta after alpha; beta retries; two \
                     reviewers per attempt and per verification",
            "width": 3,
            "step_bound": STEPS,
            "runs": runs,
        }),
    );
}

fn reduced_limit_run(
    index: usize,
    limited: &Limited,
    order: Adverse,
    seed: u64,
) -> (serde_json::Value, bool, bool) {
    let tasks = mixed();
    let tag = format!("interleaving-deadlock-{index}");
    let plans = WidePlans {
        pool: limited.pool.clone(),
        pools: limited.pools.clone(),
        ..two_reviewers()
    };
    let judge = WidePlans {
        pool: limited.pool.clone(),
        pools: limited.pools.clone(),
        ..two_reviewers()
    };
    let runner = if limited.reasks {
        reasking(&tasks, &BETA_RETRIES)
    } else {
        holding(&tasks, &BETA_RETRIES)
    };
    let mut wide = Wide::started_with(&tag, &tasks, 3, plans, runner);
    if limited.reasks {
        wide.env.adapters =
            std::sync::Arc::new(crate::engine::topology::scaffold::ScaffoldAdapters::echoing());
    }
    let double = std::sync::Arc::clone(&wide.env.runner);
    let mut interleaver = Interleaver::new(&double, seed, order);
    let mut hooks = Tracing::over(&wide.env, Killer::default());
    let pipelines = wide.env.pipelines_limited(SlotLimitsOf::Exactly(1, 1));
    let outcome = wide.run.run_concurrently(
        &wide.env.seams(),
        &pipelines,
        &mut hooks,
        Some(&mut interleaver),
    );
    let what = format!("{} / {} {seed:#x}", limited.name, order.name());
    let progress = outcome.unwrap_or_else(|error| panic!("{what}: {error}"));
    assert_eq!(outcome_of(&progress), RunOutcome::Complete, "{what}");
    let ledgers = std::mem::take(&mut hooks.ledgers);
    assert_eq!(
        ledgers.iter().map(|at| at.appended).collect::<Vec<_>>(),
        hooks
            .states
            .iter()
            .map(|(length, _)| *length)
            .collect::<Vec<_>>(),
        "{what}: the broker's ledgers are read after every append the fold is"
    );
    let accounting = ledger_problems(&ledgers);
    assert!(accounting.is_empty(), "{what}: {accounting:#?}");
    let waited = ledgers.iter().any(|at| !at.queued.is_empty());
    let points = std::mem::take(&mut interleaver.points);
    drop(interleaver);
    assert!(
        points.len() <= STEPS,
        "{what}: {} scheduler steps against a bound of {STEPS}",
        points.len()
    );
    let ran = wide.env.runner.ran();
    let over = held_over_limits(&points, &ran, &judge, 1, 1);
    assert!(over.is_empty(), "{what}: {over:#?}");
    let reasks = ran
        .iter()
        .filter(|entry| {
            matches!(
                entry.invocation,
                InvocationId::Attempt {
                    role: AttemptRole::ReviewReask(_),
                    ..
                } | InvocationId::Sequence {
                    role: SequenceRole::ReviewReask(_),
                    ..
                }
            )
        })
        .count();
    assert_eq!(reasks > 0, limited.reasks, "{what}: {reasks} re-asks");
    let verifying_beside_attempts = points.iter().any(|point| {
        point
            .invoking
            .iter()
            .any(|held| matches!(held, InvocationId::Sequence { .. }))
            && point
                .invoking
                .iter()
                .any(|held| matches!(held, InvocationId::Attempt { .. }))
    });
    let slotted = ran
        .iter()
        .filter(|entry| is_slotted(&entry.invocation))
        .count();
    let ledger = wide.run.broker_mut().invocations();
    assert!(ledger.balances(), "{what}");
    assert_eq!(
        (
            usize::try_from(ledger.slots().granted()).expect("a small count"),
            usize::try_from(ledger.slots().released()).expect("a small count"),
        ),
        (slotted, slotted),
        "{what}: every pair granted was released once"
    );
    (
        serde_json::json!({
            "limits": limited.name,
            "per_agent": 1,
            "per_pool": 1,
            "reasks": reasks,
            "order": order.name(),
            "seed": seed,
            "steps": points.len(),
            "processes": ran.len(),
            "pairs_granted_and_released": slotted,
            "a_verification_beside_attempts": verifying_beside_attempts,
            "outcome": "Complete",
        }),
        verifying_beside_attempts,
        waited,
    )
}

pub(super) fn run_a_scheduler_that_stops_releasing_ends_the_run_as_stuck_rather_than_hanging() {
    bounded("the run whose scheduler stops releasing", stuck_run);
}

fn stuck_run() {
    let tasks = three();
    let mut wide = Wide::started_with(
        "interleaving-stuck",
        &tasks,
        3,
        WidePlans::default(),
        holding(&tasks, &[]),
    );
    let double = std::sync::Arc::clone(&wide.env.runner);
    let mut releases = 0_u32;
    let mut scheduler = Scheduler::scripted(
        &double,
        Box::new(|view: &Quiescent<'_>| {
            if releases < 3 {
                releases += 1;
                released(view, |_| true)
            } else {
                Some(Release::Nothing)
            }
        }),
    );
    let error = drive(&mut wide, Some(&mut scheduler))
        .expect_err("a run nothing is released in ends with an error");
    drop(scheduler);
    let message = error.to_string();
    assert!(
        message.contains("released nothing") && message.contains("resumable"),
        "{message}"
    );
    let endings = wide.env.runner.endings();
    assert!(
        endings
            .iter()
            .any(|(_, ending)| *ending == crate::engine::topology::scaffold::Ending::Cancelled),
        "the invocations held when the run stuck were cancelled: {endings:?}"
    );
    let kinds = kinds_of(&wide.env.durable_events());
    assert!(!kinds.contains(&"run_finished"), "{kinds:?}");
    assert!(!wide.run.fold().is_poisoned());
    let ledger = wide.run.broker_mut().invocations();
    assert!(
        ledger.balances() && ledger.running().is_empty() && ledger.pending().is_empty(),
        "every registration settled: running {:?}, pending {:?}",
        ledger.running(),
        ledger.pending()
    );
    export(
        "seam/deadlock-freedom",
        &serde_json::json!({
            "rule": "a stuck run is an error, never a hang",
            "released_before_stopping": 3,
            "error": message,
            "run_finished_appended": false,
            "ledger_balanced": true,
        }),
    );
}
