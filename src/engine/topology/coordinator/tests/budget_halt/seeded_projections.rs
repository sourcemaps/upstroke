#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;

pub(in super::super) fn key_of(value: &serde_json::Value) -> Option<u64> {
    let data = value.get("data")?;
    data.get("key")
        .and_then(serde_json::Value::as_u64)
        .or_else(|| {
            data.get("candidate")
                .and_then(|candidate| candidate.get("key"))
                .and_then(serde_json::Value::as_u64)
        })
}

pub(in super::super) fn dispatched_bases(events: &[TopologyEvent]) -> BTreeMap<u32, String> {
    events
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::TaskDispatched { data } => {
                Some((data.key.0, data.base_sha.0.clone()))
            }
            _ => None,
        })
        .collect()
}

pub(in super::super) fn canonical(
    events: &[TopologyEvent],
    run_id: &str,
) -> Vec<serde_json::Value> {
    const DROPPED: [&str; 10] = [
        "run_id",
        "incarnation",
        "integration_ref",
        "execution_root",
        "private_dir",
        "upstroke_version",
        "plan_path",
        "config_path",
        "worktree_path",
        "runner",
    ];
    const COMMITS: [&str; 8] = [
        "commit_sha",
        "base_sha",
        "parent_sha",
        "expected_head",
        "proposed_sha",
        "candidate_sha",
        "rejecting_head",
        "merged_sha",
    ];
    fn scrub(value: &mut serde_json::Value, labels: &mut BTreeMap<String, String>, run_id: &str) {
        match value {
            serde_json::Value::Object(map) => {
                for dropped in DROPPED {
                    map.remove(dropped);
                }
                if let Some(serde_json::Value::Object(limits)) = map.get_mut("limits") {
                    limits.remove("max_parallel");
                }
                map.retain(|_, inner| {
                    !matches!(inner, serde_json::Value::String(text) if text.contains(run_id))
                });
                for (field, inner) in map.iter_mut() {
                    match inner {
                        serde_json::Value::String(sha) if COMMITS.contains(&field.as_str()) => {
                            let next = format!("commit-{}", labels.len());
                            // The map keeps the SHA and each field owns its label.
                            *sha = labels.entry(sha.clone()).or_insert(next).clone();
                        }
                        _ => scrub(inner, labels, run_id),
                    }
                }
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    scrub(item, labels, run_id);
                }
            }
            _ => {}
        }
    }
    let mut labels = BTreeMap::new();
    events
        .iter()
        .map(|event| {
            let mut value = serde_json::to_value(&event.body).expect("an event serializes");
            scrub(&mut value, &mut labels, run_id);
            value
        })
        .collect()
}

fn per_key(projection: &[serde_json::Value]) -> BTreeMap<u64, Vec<serde_json::Value>> {
    let mut keyed: BTreeMap<u64, Vec<serde_json::Value>> = BTreeMap::new();
    for value in projection {
        if let Some(key) = key_of(value) {
            // Each task trace owns its events independently of the borrowed projection.
            keyed.entry(key).or_default().push(value.clone());
        }
    }
    keyed
}

const ATTEMPT_LEVEL: [&str; 5] = [
    "task_dispatched",
    "attempt_started",
    "attempt_finished",
    "candidate_prepared",
    "task_candidate_created",
];

const ONE_SUCCEEDING_ATTEMPT: [&str; 4] = [
    "task_dispatched",
    "attempt_started",
    "candidate_prepared",
    "task_candidate_created",
];

pub(in super::super) fn attempt_level(
    events: &[TopologyEvent],
    run_id: &str,
) -> BTreeMap<u64, Vec<String>> {
    let mut traces: BTreeMap<u64, Vec<TopologyEvent>> = BTreeMap::new();
    for event in events
        .iter()
        .filter(|event| ATTEMPT_LEVEL.contains(&event.body.kind()))
    {
        let key = event
            .body
            .key()
            .expect("an attempt-level event names its task");
        // §6: canonical() labels one slice of events and a key's trace is not contiguous in
        // the log, so each selected event is copied into its own key's trace.
        traces
            .entry(u64::from(key.0))
            .or_default()
            .push(event.clone());
    }
    traces
        .into_iter()
        .map(|(key, trace)| {
            let projected = canonical(&trace, run_id)
                .iter()
                .map(ToString::to_string)
                .collect();
            (key, projected)
        })
        .collect()
}

fn projected_kinds(values: &[String]) -> Vec<String> {
    values
        .iter()
        .map(|value| {
            serde_json::from_str::<serde_json::Value>(value)
                .expect("a projected event is JSON")
                .get("event")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned()
        })
        .collect()
}

pub(in super::super) fn attempt_level_problems(
    keyed: &BTreeMap<u64, Vec<String>>,
    keys: &[u64],
) -> BTreeMap<u64, String> {
    let mut problems: BTreeMap<u64, String> = keyed
        .keys()
        .filter(|key| !keys.contains(key))
        .map(|key| (*key, "projected, and not an expected key".to_owned()))
        .collect();
    for key in keys {
        let kinds = projected_kinds(keyed.get(key).map(Vec::as_slice).unwrap_or_default());
        if kinds != ONE_SUCCEEDING_ATTEMPT {
            problems.insert(
                *key,
                format!("projects {kinds:?}, not {ONE_SUCCEEDING_ATTEMPT:?}"),
            );
        }
    }
    problems
}

pub(in super::super) fn final_tree(wide: &Wide) -> String {
    let head = wide.env.head(&wide.run);
    crate::workspace_manager::fixture::git(
        &wide.env.fixture.base,
        &["rev-parse", &format!("{head}^{{tree}}")],
    )
}

pub(super) fn one_seed_reproduces_one_run_down_to_what_each_process_saw_when_it_started() {
    type Started = Vec<(String, Vec<String>, String)>;
    let tasks = three();
    let mut reference: Option<(Vec<InvocationId>, Started, String)> = None;
    for run in scheduled_here(0..3, &[0, 1]) {
        let runner = holding(&tasks, &[]);
        let plans = WidePlans {
            reviewers: 2,
            verify_reviewers: 2,
            ..WidePlans::default()
        };
        let mut wide = Wide::started_with(
            &format!("coordinator-one-seed-{run}"),
            &tasks,
            3,
            plans,
            runner,
        );
        let runner = std::sync::Arc::clone(&wide.env.runner);
        let mut scheduler = Scheduler::seeded(&runner, 11);
        let progress = drive(&mut wide, Some(&mut scheduler))
            .unwrap_or_else(|error| panic!("run {run}: {error}"));
        let released = scheduler.released.clone();
        drop(scheduler);
        assert_eq!(outcome_of(&progress), RunOutcome::Complete, "run {run}");
        let started: Started = wide
            .env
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
            .collect();
        let run_id = wide.run.fold().started().expect("started").run_id.clone();
        let log = serde_json::to_string(&canonical(&wide.env.durable_events(), &run_id))
            .expect("serializes");
        let observed = (released, started, log);
        match &reference {
            None => reference = Some(observed),
            Some(expected) => assert_eq!(
                &observed, expected,
                "run {run} of seed 11 released, started or logged something run 0 did not"
            ),
        }
    }
}

pub(super) fn out_of_order_completions_bind_to_their_own_identities_under_seeded_permutations() {
    let tasks = three();
    let mut reference: Option<BTreeMap<u64, Vec<String>>> = None;
    for seed in scheduled_here(0..16, &[0, 1]) {
        let runner = holding(&tasks, &[]);
        let mut wide = Wide::started_with(
            &format!("coordinator-seed-{seed}"),
            &tasks,
            3,
            WidePlans::default(),
            runner,
        );
        let runner = std::sync::Arc::clone(&wide.env.runner);
        let mut scheduler = Scheduler::seeded(&runner, seed);
        let progress = drive(&mut wide, Some(&mut scheduler))
            .unwrap_or_else(|error| panic!("seed {seed}: {error}"));
        drop(scheduler);
        assert_eq!(outcome_of(&progress), RunOutcome::Complete, "seed {seed}");
        let events = wide.env.durable_events();
        let run_id = wide.run.fold().started().expect("started").run_id.clone();
        let keyed = attempt_level(&events, &run_id);
        let problems = attempt_level_problems(&keyed, &[0, 1, 2]);
        assert!(problems.is_empty(), "seed {seed}: {problems:#?}");
        match &reference {
            None => reference = Some(keyed),
            Some(expected) => assert_eq!(
                &keyed, expected,
                "seed {seed}: a key's attempt-level events differ from seed 0's"
            ),
        }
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
            "seed {seed}: the queue integrated in `task_candidate_created` order"
        );
        assert!(wide.run.invocations_balance(), "seed {seed}");
        replay_equals_live(&wide);
    }
}

pub(super) fn independent_tasks_dispatch_together_and_keep_per_key_projections_under_every_seed() {
    let tasks = three();
    let mut reference: Option<(BTreeMap<u64, Vec<String>>, String)> = None;
    for seed in scheduled_here(0..8, &[0, 1]) {
        let runner = holding(&tasks, &[]);
        let mut wide = Wide::started_with(
            &format!("coordinator-st08-{seed}"),
            &tasks,
            3,
            WidePlans::default(),
            runner,
        );
        let runner = std::sync::Arc::clone(&wide.env.runner);
        let mut scheduler = Scheduler::seeded(&runner, seed ^ 0x5EED);
        drive(&mut wide, Some(&mut scheduler))
            .unwrap_or_else(|error| panic!("seed {seed}: {error}"));
        drop(scheduler);
        let events = wide.env.durable_events();
        let kinds = kinds_of(&events);
        let first_settlement = position(&kinds, "candidate_prepared", 0);
        assert!(
            position(&kinds, "task_dispatched", 2) < first_settlement,
            "seed {seed}: every independent task was dispatched before any completion: \
             {kinds:?}"
        );
        let bases: Vec<String> = dispatched_bases(&events).into_values().collect();
        assert!(
            bases.windows(2).all(|pair| pair.first() == pair.get(1)),
            "seed {seed}: the independent tasks share one base: {bases:?}"
        );
        let run_id = wide.run.fold().started().expect("started").run_id.clone();
        let keyed = attempt_level(&events, &run_id);
        let problems = attempt_level_problems(&keyed, &[0, 1, 2]);
        assert!(problems.is_empty(), "seed {seed}: {problems:#?}");
        let observed = (keyed, final_tree(&wide));
        match &reference {
            None => reference = Some(observed),
            Some(expected) => assert_eq!(
                &observed, expected,
                "seed {seed}: per-key projection or final tree differs"
            ),
        }
    }
}

pub(super) fn selecting_attempt_level_events_by_a_kind_field_keeps_nothing_and_is_rejected() {
    let tasks = three();
    let mut wide = Wide::started("coordinator-st08-kind-field", &tasks, 3);
    let progress = drive(&mut wide, None).expect("the run completes");
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);
    let events = wide.env.durable_events();
    let run_id = wide.run.fold().started().expect("started").run_id.clone();
    let by_kind_field: BTreeMap<u64, Vec<String>> = per_key(&canonical(&events, &run_id))
        .into_iter()
        .map(|(key, values)| {
            let kept = values
                .into_iter()
                .filter(|value| {
                    value
                        .get("kind")
                        .and_then(serde_json::Value::as_str)
                        .is_some_and(|kind| ATTEMPT_LEVEL.contains(&kind))
                })
                .map(|value| value.to_string())
                .collect();
            (key, kept)
        })
        .collect();
    assert_eq!(
        by_kind_field,
        BTreeMap::from([(0, Vec::new()), (1, Vec::new()), (2, Vec::new())]),
        "a top-level `kind` field selects nothing from events tagged `event`"
    );
    let rejected: Vec<u64> = attempt_level_problems(&by_kind_field, &[0, 1, 2])
        .into_keys()
        .collect();
    assert_eq!(
        rejected,
        vec![0, 1, 2],
        "every key's empty projection is rejected"
    );
    let problems = attempt_level_problems(&attempt_level(&events, &run_id), &[0, 1, 2]);
    assert!(problems.is_empty(), "{problems:#?}");
}

pub(super) fn a_keys_attempt_level_projection_depends_on_its_own_trace_alone() {
    const RETRIED: [&str; 6] = [
        "task_dispatched",
        "attempt_started",
        "attempt_finished",
        "attempt_started",
        "candidate_prepared",
        "task_candidate_created",
    ];
    let tasks = three();
    let mut wide = Wide::started_with(
        "coordinator-st08-own-trace",
        &tasks,
        3,
        WidePlans::default(),
        RecordingRunner::new().answering(wide_responder(&tasks, &[(1, 1)])),
    );
    let progress = drive(&mut wide, None).expect("the run completes");
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);
    let events = wide.env.durable_events();
    let run_id = wide.run.fold().started().expect("started").run_id.clone();
    let keyed = attempt_level(&events, &run_id);
    let kinds: BTreeMap<u64, Vec<String>> = keyed
        .iter()
        .map(|(key, values)| (*key, projected_kinds(values)))
        .collect();
    assert_eq!(
        kinds,
        BTreeMap::from([
            (0, Vec::from(ONE_SUCCEEDING_ATTEMPT.map(str::to_owned))),
            (1, Vec::from(RETRIED.map(str::to_owned))),
            (2, Vec::from(ONE_SUCCEEDING_ATTEMPT.map(str::to_owned))),
        ]),
        "beta's failed first gate settles its first attempt by `attempt_finished` and retries \
         it in the same generation; alpha and gamma settle by `candidate_prepared` alone"
    );

    let prepared: Vec<u32> = events
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::CandidatePrepared { data } => Some(data.key.0),
            _ => None,
        })
        .collect();
    let differing = |log: &[TopologyEvent]| -> Vec<u64> {
        let projected = attempt_level(log, &run_id);
        keyed
            .keys()
            .filter(|key| projected.get(*key) != keyed.get(*key))
            .copied()
            .collect()
    };
    let numbered_over_the_log = |log: &[TopologyEvent]| {
        let selected: Vec<serde_json::Value> = log
            .iter()
            .zip(canonical(log, &run_id))
            .filter(|(event, _)| ATTEMPT_LEVEL.contains(&event.body.kind()))
            .map(|(_, value)| value)
            .collect();
        per_key(&selected)
    };
    // §6: each variant below is an owned copy of the run's log, and the tree OID one of them
    // plants is an owned copy of gamma's; the log itself stays the reference each variant meets.
    let mut reordered = events.clone();
    reordered.sort_by_key(|event| match event.body.key() {
        Some(key) if ATTEMPT_LEVEL.contains(&event.body.kind()) => {
            (0, prepared.iter().rev().position(|first| *first == key.0))
        }
        _ => (1, None),
    });
    assert_eq!(
        attempt_level(&reordered, &run_id),
        keyed,
        "the keys' traces in the reverse of the order their candidates were prepared in, every \
         other event after them: no key's projection changes"
    );
    assert_ne!(
        numbered_over_the_log(&reordered),
        numbered_over_the_log(&events),
        "the control: commit labels numbered over the whole log do change under that reordering"
    );

    let mut broken = events.clone();
    let alpha_base = dispatched_bases(&events)
        .remove(&0)
        .expect("alpha was dispatched");
    broken
        .iter_mut()
        .find_map(|event| match &mut event.body {
            TopologyEventBody::TaskCandidateCreated { data }
                if data.candidate.key == TaskKey(0) =>
            {
                Some(data)
            }
            _ => None,
        })
        .expect("alpha's candidate was created")
        .candidate
        .commit_sha = crate::topology::events::CommitSha(alpha_base);
    assert_eq!(
        differing(&broken),
        vec![0],
        "alpha's candidate created as its base commit rather than its prepared one changes \
         alpha's projection, and only alpha's"
    );

    let gamma_tree = events
        .iter()
        .find_map(|event| match &event.body {
            TopologyEventBody::CandidatePrepared { data } if data.key == TaskKey(2) => {
                Some(data.tree_sha.clone())
            }
            _ => None,
        })
        .expect("gamma's candidate was prepared");
    let mut retreed = events.clone();
    retreed
        .iter_mut()
        .find_map(|event| match &mut event.body {
            TopologyEventBody::CandidatePrepared { data } if data.key == TaskKey(0) => Some(data),
            _ => None,
        })
        .expect("alpha's candidate was prepared")
        .tree_sha = gamma_tree;
    assert_eq!(
        differing(&retreed),
        vec![0],
        "alpha's candidate carrying gamma's tree OID changes alpha's projection, and only \
         alpha's"
    );
}

pub(super) fn a_chain_plan_projects_identically_at_widths_three_and_one() {
    let tasks = [
        WideTask::independent("alpha"),
        WideTask::after("beta", &["alpha"]),
        WideTask::after("gamma", &["beta"]),
    ];
    let mut narrow = Wide::started("coordinator-chain-one", &tasks, 1);
    let mut hooks = narrow.env.hooks();
    let seams = narrow.env.seams();
    let mut steps = 0_u32;
    loop {
        steps += 1;
        assert!(steps < 200, "the width-1 loop did not finish");
        match narrow.run.step(&seams, &mut hooks).expect("a step") {
            Progress::Finished { outcome, .. } => {
                assert_eq!(outcome, RunOutcome::Complete);
                break;
            }
            _ => continue,
        }
    }
    let mut wide = Wide::started("coordinator-chain-three", &tasks, 3);
    let progress = drive(&mut wide, None).expect("the width-3 run completes");
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);

    let run_id = wide.run.fold().started().expect("started").run_id.clone();
    let one = serde_json::to_string(&canonical(&narrow.env.durable_events(), &run_id))
        .expect("serializes");
    let three =
        serde_json::to_string(&canonical(&wide.env.durable_events(), &run_id)).expect("serializes");
    assert_eq!(
        one, three,
        "a chain's canonical projections at widths 1 and 3 are byte-identical"
    );
    assert_eq!(final_tree(&narrow), final_tree(&wide));
}
