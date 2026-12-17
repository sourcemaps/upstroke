#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

type PermuteTask = fn(&mut Task);

fn unordered_chain(task: &str) -> ChainSummary {
    let tiers = vec![Tier::Mid, Tier::Frontier, Tier::Small];
    ChainSummary {
        task: task.to_owned(),
        attempts_per: 2,
        bindings: Some(
            tiers
                .iter()
                .map(|tier| BindingSummary {
                    tier: *tier,
                    agent: format!("{task}-{tier}-agent"),
                    model: format!("{task}-{tier}-model"),
                    pinned: *tier == Tier::Frontier,
                })
                .collect(),
        ),
        tiers,
    }
}

fn expected_ladder(plan: &Plan, task: &str) -> FrozenLadder {
    let chain = varied_chain(task);
    FrozenLadder {
        rungs: chain
            .bindings
            .expect("the varied fixture records bindings")
            .into_iter()
            .map(|binding| FrozenRung {
                tier: binding.tier,
                agent: binding.agent,
                model: binding.model,
                pinned: binding.pinned,
            })
            .collect(),
        floor: plan
            .tasks
            .iter()
            .find(|candidate| candidate.id.as_str() == task)
            .expect("the varied fixture's task")
            .min_tier,
        ceiling: chain.tiers.iter().copied().max(),
        attempts_per: chain.attempts_per,
        tiers: chain.tiers,
        effort: sample_effort(),
        admission: Admission::Runnable,
    }
}

fn artifact_order_plan() -> Plan {
    let mut plan = dependency_order_plan();
    let omega = plan.tasks.last_mut().expect("omega is the last task");
    omega.artifacts_in = ["contract", "api", "schema"]
        .into_iter()
        .map(ArtifactId::from)
        .collect();
    omega.artifacts_out = ["omega-out", "audit", "notes"]
        .into_iter()
        .map(ArtifactId::from)
        .collect();
    plan
}

#[test]
fn keys_are_dense_and_assigned_in_plan_order() {
    let plan = sample_plan();
    let registry = registry_of(&plan);

    let keyed: Vec<(u32, &str)> = registry
        .entries()
        .iter()
        .map(|entry| (entry.key.0, entry.display_id.as_str()))
        .collect();
    assert_eq!(
        keyed,
        vec![(0, "zeta"), (1, "alpha"), (2, "mid")],
        "keys are dense from 0 in plan order — not in display-id order, and not in \
         topological order"
    );

    assert_eq!(registry.len(), 3);
    assert!(!registry.is_empty());
    for (index, entry) in registry.entries().iter().enumerate() {
        assert_eq!(entry.key.index(), index);
        assert_eq!(registry.key_of(entry.display_id.as_str()), Some(entry.key));
        assert_eq!(
            registry.get(entry.key).map(|found| &found.display_id),
            Some(&entry.display_id)
        );
        assert_eq!(entry.origin, Origin::Original);
        assert_eq!(entry.lineage, None);
    }
    assert_eq!(registry.key_of("no-such-task"), None);
    assert_eq!(registry.get(TaskKey(3)), None);
}

#[test]
fn amend_text_keeps_the_display_index() {
    let before = registry_of(&sample_plan());
    let key = before.key_of("alpha").expect("alpha is registered");
    let old = before.get(key).expect("alpha's entry").clone();
    assert_ne!(
        before.entries().first().map(|entry| entry.key),
        Some(key),
        "the amended entry must not be the first"
    );

    let title = "alpha, amended".to_owned();
    let body = "alpha's amended body".to_owned();
    let acceptance = vec!["the amended check passes".to_owned()];
    let path_hints = vec!["src/amended.rs".to_owned()];
    assert_ne!(title, old.spec.title);
    assert_ne!(body, old.spec.body);
    assert_ne!(acceptance, old.spec.acceptance);
    assert_ne!(path_hints, old.spec.path_hints);
    assert!(
        before
            .entries()
            .iter()
            .all(|entry| entry.display_id.as_str() != title),
        "the new title must be no task's display id"
    );

    let mut registry = before.clone();
    registry.amend_text(
        key,
        title.clone(),
        body.clone(),
        acceptance.clone(),
        path_hints.clone(),
    );

    let amended = registry.get(key).expect("the amended entry");
    assert_eq!(amended.spec.title, title);
    assert_eq!(amended.spec.body, body);
    assert_eq!(amended.spec.acceptance, acceptance);
    assert_eq!(amended.spec.path_hints, path_hints);
    let mut restored = amended.clone();
    restored.spec.title.clone_from(&old.spec.title);
    restored.spec.body.clone_from(&old.spec.body);
    restored.spec.acceptance.clone_from(&old.spec.acceptance);
    restored.spec.path_hints.clone_from(&old.spec.path_hints);
    assert_eq!(
        restored, old,
        "with its four fields set back, the amended entry is not its old self"
    );

    assert_eq!(registry.len(), before.len());
    for (entry, base) in registry.entries().iter().zip(before.entries()) {
        if base.key != key {
            assert_eq!(
                entry, base,
                "amending `alpha` moved `{}`, which it does not own",
                base.display_id
            );
        }
    }

    for base in before.entries() {
        let id = base.display_id.as_str();
        assert_eq!(
            registry.key_of(id),
            before.key_of(id),
            "`{id}` resolves differently after the amendment"
        );
    }
    for text in [&title, &old.spec.title] {
        assert_eq!(
            registry.key_of(text),
            before.key_of(text),
            "the title `{text}` resolves differently after the amendment"
        );
    }
    assert_eq!(registry.originals_len(), before.originals_len());

    let mut set_back = registry.clone();
    for entry in &mut set_back.entries {
        if entry.key == key {
            entry.clone_from(&restored);
        }
    }
    assert_eq!(set_back.digest(), before.digest());
    assert_eq!(set_back, before);

    for absent in [TaskKey(3), TaskKey(u32::MAX)] {
        assert_eq!(before.get(absent), None);
        let mut untouched = before.clone();
        untouched.amend_text(
            absent,
            title.clone(),
            body.clone(),
            acceptance.clone(),
            path_hints.clone(),
        );
        assert_eq!(
            untouched, before,
            "amending the absent key {absent} moved the registry"
        );
    }
}

#[test]
fn dependencies_are_stored_as_keys_and_projected_as_written() {
    let plan = sample_plan();
    let registry = registry_of(&plan);

    let deps: Vec<(&str, Vec<u32>, Vec<&str>)> = registry
        .entries()
        .iter()
        .map(|entry| {
            (
                entry.display_id.as_str(),
                entry.deps.iter().map(|key| key.0).collect(),
                entry.display_deps.iter().map(TaskId::as_str).collect(),
            )
        })
        .collect();

    assert_eq!(
        deps,
        vec![
            ("zeta", vec![1], vec!["alpha"]),
            ("alpha", vec![], vec![]),
            ("mid", vec![1, 0], vec!["alpha", "zeta"]),
        ]
    );

    let plan = dependency_order_plan();
    let registry =
        originals_of(&plan, &started_for(&plan)).expect("the dependency-order record is complete");
    let omega = registry
        .get(registry.key_of("omega").expect("omega is registered"))
        .expect("omega's entry");

    let written: Vec<&str> = omega.display_deps.iter().map(TaskId::as_str).collect();
    assert_eq!(
        written,
        vec!["zeta", "alpha", "echo", "beta"],
        "display dependencies are the plan's own order, not a sorted one"
    );
    assert_eq!(
        omega.deps,
        vec![TaskKey(0), TaskKey(2), TaskKey(1), TaskKey(3)],
        "and the keys are those ids resolved in place, not a sorted or a positional list"
    );

    for (what, ordered) in [
        ("sorted", {
            let mut sorted = written.clone();
            sorted.sort_unstable();
            sorted
        }),
        ("reverse-sorted", {
            let mut reversed = written.clone();
            reversed.sort_unstable_by(|left, right| right.cmp(left));
            reversed
        }),
    ] {
        assert_ne!(
            written, ordered,
            "the fixture's dependency list must not already be in {what} order"
        );
    }
    let keys: Vec<u32> = omega.deps.iter().map(|key| key.0).collect();
    assert_ne!(keys, vec![0, 1, 2, 3], "nor may the keys already be sorted");
    assert_ne!(keys, vec![3, 2, 1, 0], "nor reverse-sorted");

    for (position, (key, display)) in omega.deps.iter().zip(&omega.display_deps).enumerate() {
        assert_eq!(
            registry.get(*key).map(|entry| &entry.display_id),
            Some(display),
            "the key and the display id at position {position} name different tasks"
        );
    }

    assert_eq!(
        omega
            .legacy_task()
            .depends_on
            .iter()
            .map(TaskId::as_str)
            .collect::<Vec<_>>(),
        written
    );
}

#[test]
fn artifact_lists_keep_the_order_the_plan_wrote_them_in() {
    let plan = artifact_order_plan();
    let registry =
        originals_of(&plan, &started_for(&plan)).expect("the artifact-order record is complete");
    let omega = registry
        .get(registry.key_of("omega").expect("omega is registered"))
        .expect("omega's entry");

    assert_eq!(
        omega
            .spec
            .artifacts_in
            .iter()
            .map(ArtifactId::as_str)
            .collect::<Vec<_>>(),
        vec!["contract", "api", "schema"]
    );
    assert_eq!(
        omega
            .spec
            .artifacts_out
            .iter()
            .map(ArtifactId::as_str)
            .collect::<Vec<_>>(),
        vec!["omega-out", "audit", "notes"]
    );

    for (what, list) in [
        ("artifacts in", &omega.spec.artifacts_in),
        ("artifacts out", &omega.spec.artifacts_out),
    ] {
        let written: Vec<&str> = list.iter().map(ArtifactId::as_str).collect();
        let mut sorted = written.clone();
        sorted.sort_unstable();
        assert_ne!(
            written, sorted,
            "the fixture's {what} list must not already be sorted"
        );
        sorted.reverse();
        assert_ne!(written, sorted, "nor reverse-sorted, for the same reason");
    }

    assert_eq!(
        normalized_bytes(&round_tripped(&plan)),
        normalized_bytes(&plan),
        "an artifact list came back in an order the frozen plan did not write"
    );

    let baseline = registry.canonical_bytes();
    let permutations: [(&str, PermuteTask); 2] = [
        ("artifacts in", |task| task.artifacts_in.swap(0, 1)),
        ("artifacts out", |task| task.artifacts_out.swap(0, 1)),
    ];
    for (what, permute) in permutations {
        let mut moved = artifact_order_plan();
        permute(moved.tasks.last_mut().expect("omega is the last task"));
        let rebuilt = originals_of(&moved, &started_for(&moved))
            .expect("a permuted artifact list still builds");
        assert_ne!(
            rebuilt.canonical_bytes(),
            baseline,
            "permuting {what} left the canonical bytes where they were"
        );
    }
}

#[test]
fn the_frozen_ladder_is_the_chain_the_run_recorded() {
    let plan = sample_plan();
    let registry = registry_of(&plan);

    for entry in registry.entries() {
        let id = &entry.display_id;
        assert_eq!(entry.ladder.tiers, vec![Tier::Small, Tier::Mid], "{id}");
        assert_eq!(entry.ladder.attempts_per, 2, "{id}");
        assert_eq!(
            entry.ladder.rungs,
            vec![
                FrozenRung {
                    tier: Tier::Small,
                    agent: "claude-code".to_owned(),
                    model: "claude-haiku-4-5".to_owned(),
                    pinned: false,
                },
                FrozenRung {
                    tier: Tier::Mid,
                    agent: "codex".to_owned(),
                    model: "gpt-5.6-sol".to_owned(),
                    pinned: true,
                },
            ],
            "{id}"
        );
        assert_eq!(
            entry.ladder.floor,
            Some(Tier::Small),
            "{id}: the task's min="
        );
        assert_eq!(
            entry.ladder.ceiling,
            Some(Tier::Mid),
            "{id}: the top of the frozen chain, which a repair may not exceed"
        );
        assert_eq!(entry.ladder.admission, Admission::Runnable, "{id}");
        assert_eq!(
            entry.ladder.effort,
            sample_effort(),
            "{id}: the whole resolved standard, not one member of it"
        );
    }
}

#[test]
fn each_entry_takes_the_chain_recorded_for_its_own_display_id() {
    let plan = varied_plan();
    let started = varied_started_for(&plan);
    let registry = originals_of(&plan, &started).expect("the varied record is complete");

    let ladders: Vec<&FrozenLadder> = registry
        .entries()
        .iter()
        .map(|entry| &entry.ladder)
        .collect();
    assert_eq!(ladders.len(), 3);
    for (index, left) in ladders.iter().enumerate() {
        for right in &ladders[index + 1..] {
            assert_ne!(
                left, right,
                "the varied fixture must give no two tasks the same ladder"
            );
        }
    }

    for entry in registry.entries() {
        assert_eq!(registry.get(entry.key), Some(entry));
        assert_eq!(registry.key_of(entry.display_id.as_str()), Some(entry.key));
        assert_eq!(
            entry.ladder,
            expected_ladder(&plan, entry.display_id.as_str()),
            "`{}` (key {}) was given a ladder that is not its own",
            entry.display_id,
            entry.key
        );
    }

    let first_chain = started.chains[0].task.as_str();
    for (index, entry) in registry.entries().iter().enumerate() {
        let positional = started.chains[index].task.as_str();
        assert_ne!(
            positional,
            entry.display_id.as_str(),
            "the record's chain order must stay a derangement of plan order"
        );
        assert_ne!(
            entry.ladder,
            expected_ladder(&plan, positional),
            "`{}` must not be satisfiable by the chain at its own index",
            entry.display_id
        );
        if entry.display_id.as_str() != first_chain {
            assert_ne!(
                entry.ladder,
                expected_ladder(&plan, first_chain),
                "`{}` must not be satisfiable by the first recorded chain",
                entry.display_id
            );
        }
    }
}

#[test]
fn the_ladder_ceiling_is_the_highest_tier_recorded_not_an_end_of_the_list() {
    let plan = plan_of(vec![task("alpha", &[])]);
    let mut started = started_for(&plan);
    started.chains = vec![unordered_chain("alpha")];
    let registry = originals_of(&plan, &started).expect("the unordered record is complete");
    let entry = &registry.entries()[0];

    assert_eq!(
        entry.ladder.tiers,
        vec![Tier::Mid, Tier::Frontier, Tier::Small],
        "the fixture records the top rung in the middle"
    );
    assert_ne!(
        entry.ladder.tiers.first().copied(),
        Some(Tier::Frontier),
        "the first recorded tier must not be the highest, or a ceiling read off the front of \
         the list is indistinguishable from one taken over all of it"
    );
    assert_ne!(
        entry.ladder.tiers.last().copied(),
        Some(Tier::Frontier),
        "nor the last, for the same reason"
    );

    assert_eq!(
        entry.ladder.ceiling,
        Some(Tier::Frontier),
        "the ceiling is the highest tier the ladder reaches — the policy ceiling a repair \
         descended from this entry may not exceed — not whichever tier the record happened \
         to write first or last"
    );
    assert_eq!(
        entry.ladder.floor,
        Some(Tier::Small),
        "the task's min=, not a position in the recorded chain"
    );
}
