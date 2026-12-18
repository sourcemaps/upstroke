#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[test]
fn frozen_reviews_take_each_task_s_own_second_opinion_slot() {
    let plan = sample_plan();
    let registry = registry_of(&plan);
    let slots: Vec<Option<&str>> = registry
        .entries()
        .iter()
        .map(|entry| {
            entry
                .reviews
                .second_opinion
                .as_ref()
                .map(|binding| binding.model.as_str())
        })
        .collect();
    assert_eq!(
        slots,
        vec![None, Some("gpt-5.6"), None],
        "slots are read at the task's own index, so a shifted read is visible"
    );
    for entry in registry.entries() {
        assert!(entry.reviews.enabled);
        assert!(entry.reviews.alternative_available);
        assert_eq!(entry.reviews.pass_timeout_secs, 900);
        assert_eq!(
            entry.reviews.primary,
            Some(PassBinding::new("claude-code", "claude-opus-5"))
        );
        assert_eq!(
            entry.reviews.alternative,
            Some(PassBinding::new("copilot", "gpt-5.6"))
        );
    }

    let plan = varied_plan();
    let registry =
        originals_of(&plan, &varied_started_for(&plan)).expect("the varied record is complete");
    let named: Vec<(&str, Option<(&str, &str)>)> = registry
        .entries()
        .iter()
        .map(|entry| {
            (
                entry.display_id.as_str(),
                entry
                    .reviews
                    .second_opinion
                    .as_ref()
                    .map(|binding| (binding.agent.as_str(), binding.model.as_str())),
            )
        })
        .collect();
    assert_eq!(
        named,
        vec![
            ("zeta", Some(("zeta-second-agent", "second-for-zeta"))),
            ("alpha", None),
            ("mid", Some(("mid-second-agent", "second-for-mid"))),
        ],
        "each entry holds both components of the slot recorded at its own plan index"
    );

    for entry in registry.entries() {
        assert_eq!(
            entry.reviews.primary,
            Some(PassBinding::new("claude-code", "claude-opus-5"))
        );
        assert_eq!(
            entry.reviews.alternative,
            Some(PassBinding::new("copilot", "gpt-5.6"))
        );
    }
}

struct SourceCase {
    label: &'static str,
    mutate: fn(&mut RunStarted),
    restore: fn(&mut TaskEntry, &TaskEntry),
}

#[test]
fn moving_one_recorded_value_moves_exactly_the_entry_field_it_feeds() {
    let cases: [SourceCase; 13] = [
        SourceCase {
            label: "small-tier effort standard",
            mutate: |started| {
                started.effort_policy.as_mut().expect("effort policy").small = Effort::Max;
            },
            restore: |entry, base| entry.ladder.effort.small = base.ladder.effort.small,
        },
        SourceCase {
            label: "mid-tier effort standard",
            mutate: |started| {
                started.effort_policy.as_mut().expect("effort policy").mid = Effort::Max;
            },
            restore: |entry, base| entry.ladder.effort.mid = base.ladder.effort.mid,
        },
        SourceCase {
            label: "frontier-tier effort standard",
            mutate: |started| {
                started
                    .effort_policy
                    .as_mut()
                    .expect("effort policy")
                    .frontier = Effort::Low;
            },
            restore: |entry, base| entry.ladder.effort.frontier = base.ladder.effort.frontier,
        },
        SourceCase {
            label: "review effort standard",
            mutate: |started| {
                started
                    .effort_policy
                    .as_mut()
                    .expect("effort policy")
                    .review = Effort::Low;
            },
            restore: |entry, base| entry.ladder.effort.review = base.ladder.effort.review,
        },
        SourceCase {
            label: "reviews.enabled marker",
            mutate: |started| {
                started.reviews.as_mut().expect("reviews").enabled = Some(false);
            },
            restore: |entry, base| entry.reviews.enabled = base.reviews.enabled,
        },
        SourceCase {
            label: "reviews.alternative_available marker",
            mutate: |started| {
                started
                    .reviews
                    .as_mut()
                    .expect("reviews")
                    .alternative_available = Some(false);
            },
            restore: |entry, base| {
                entry.reviews.alternative_available = base.reviews.alternative_available;
            },
        },
        SourceCase {
            label: "per-pass review timeout",
            mutate: |started| {
                started.reviews.as_mut().expect("reviews").pass_timeout_secs = Some(60);
            },
            restore: |entry, base| {
                entry.reviews.pass_timeout_secs = base.reviews.pass_timeout_secs;
            },
        },
        SourceCase {
            label: "primary reviewer agent",
            mutate: |started| {
                started.reviews.as_mut().expect("reviews").primary =
                    Some(PassBinding::new("copilot", "claude-opus-5"));
            },
            restore: |entry, base| restore_agent(&mut entry.reviews.primary, &base.reviews.primary),
        },
        SourceCase {
            label: "primary reviewer model",
            mutate: |started| {
                started.reviews.as_mut().expect("reviews").primary =
                    Some(PassBinding::new("claude-code", "gpt-5.6"));
            },
            restore: |entry, base| restore_model(&mut entry.reviews.primary, &base.reviews.primary),
        },
        SourceCase {
            label: "primary reviewer absence",
            mutate: |started| {
                started.reviews.as_mut().expect("reviews").primary = None;
            },
            restore: |entry, base| entry.reviews.primary = base.reviews.primary.clone(),
        },
        SourceCase {
            label: "alternative reviewer agent",
            mutate: |started| {
                started.reviews.as_mut().expect("reviews").alternative =
                    Some(PassBinding::new("claude-code", "gpt-5.6"));
            },
            restore: |entry, base| {
                restore_agent(&mut entry.reviews.alternative, &base.reviews.alternative);
            },
        },
        SourceCase {
            label: "alternative reviewer model",
            mutate: |started| {
                started.reviews.as_mut().expect("reviews").alternative =
                    Some(PassBinding::new("copilot", "gpt-5.6-sol"));
            },
            restore: |entry, base| {
                restore_model(&mut entry.reviews.alternative, &base.reviews.alternative);
            },
        },
        SourceCase {
            label: "alternative reviewer absence",
            mutate: |started| {
                started.reviews.as_mut().expect("reviews").alternative = None;
            },
            restore: |entry, base| entry.reviews.alternative = base.reviews.alternative.clone(),
        },
    ];

    let plan = sample_plan();
    let baseline = registry_of(&plan);
    for SourceCase {
        label,
        mutate,
        restore,
    } in cases
    {
        let mut started = started_for(&plan);
        mutate(&mut started);
        let moved = originals_of(&plan, &started)
            .unwrap_or_else(|error| panic!("the {label} case must still build: {error}"));
        assert_eq!(moved.len(), baseline.len(), "{label}");

        for (index, (entry, base)) in moved.entries().iter().zip(baseline.entries()).enumerate() {
            assert_ne!(
                entry, base,
                "moving the {label} left entry {index} exactly as it was, so that field is \
                 not read from the run record"
            );
            let mut restored = entry.clone();
            restore(&mut restored, base);
            assert_eq!(
                &restored, base,
                "moving the {label} moved something else in entry {index} too, so the \
                 recorded value reaches a field it does not belong to"
            );
        }
    }
}

fn restore_agent(entry: &mut Option<PassBinding>, base: &Option<PassBinding>) {
    if let (Some(moved), Some(original)) = (entry.as_mut(), base.as_ref()) {
        moved.agent.clone_from(&original.agent);
    }
}

fn restore_model(entry: &mut Option<PassBinding>, base: &Option<PassBinding>) {
    if let (Some(moved), Some(original)) = (entry.as_mut(), base.as_ref()) {
        moved.model.clone_from(&original.model);
    }
}

struct SlotCase {
    label: &'static str,
    slot: usize,
    mutate: fn(&mut RunStarted),
    restore: fn(&mut TaskEntry, &TaskEntry),
}

#[test]
fn moving_one_second_opinion_slot_moves_exactly_that_entry_s_component() {
    let cases: [SlotCase; 7] = [
        SlotCase {
            label: "zeta's second-opinion agent",
            slot: 0,
            mutate: |started| {
                started.reviews.as_mut().expect("reviews").second_opinion[0] =
                    Some(PassBinding::new("moved-agent-for-zeta", "second-for-zeta"));
            },
            restore: |entry, base| {
                restore_agent(
                    &mut entry.reviews.second_opinion,
                    &base.reviews.second_opinion,
                );
            },
        },
        SlotCase {
            label: "zeta's second-opinion model",
            slot: 0,
            mutate: |started| {
                started.reviews.as_mut().expect("reviews").second_opinion[0] = Some(
                    PassBinding::new("zeta-second-agent", "moved-model-for-zeta"),
                );
            },
            restore: |entry, base| {
                restore_model(
                    &mut entry.reviews.second_opinion,
                    &base.reviews.second_opinion,
                );
            },
        },
        SlotCase {
            label: "zeta's second-opinion absence",
            slot: 0,
            mutate: |started| {
                started.reviews.as_mut().expect("reviews").second_opinion[0] = None;
            },
            restore: |entry, base| {
                entry.reviews.second_opinion = base.reviews.second_opinion.clone();
            },
        },
        SlotCase {
            label: "mid's second-opinion agent",
            slot: 2,
            mutate: |started| {
                started.reviews.as_mut().expect("reviews").second_opinion[2] =
                    Some(PassBinding::new("moved-agent-for-mid", "second-for-mid"));
            },
            restore: |entry, base| {
                restore_agent(
                    &mut entry.reviews.second_opinion,
                    &base.reviews.second_opinion,
                );
            },
        },
        SlotCase {
            label: "mid's second-opinion model",
            slot: 2,
            mutate: |started| {
                started.reviews.as_mut().expect("reviews").second_opinion[2] =
                    Some(PassBinding::new("mid-second-agent", "moved-model-for-mid"));
            },
            restore: |entry, base| {
                restore_model(
                    &mut entry.reviews.second_opinion,
                    &base.reviews.second_opinion,
                );
            },
        },
        SlotCase {
            label: "mid's second-opinion absence",
            slot: 2,
            mutate: |started| {
                started.reviews.as_mut().expect("reviews").second_opinion[2] = None;
            },
            restore: |entry, base| {
                entry.reviews.second_opinion = base.reviews.second_opinion.clone();
            },
        },
        SlotCase {
            label: "alpha's second-opinion presence",
            slot: 1,
            mutate: |started| {
                started.reviews.as_mut().expect("reviews").second_opinion[1] =
                    Some(PassBinding::new("alpha-second-agent", "second-for-alpha"));
            },
            restore: |entry, base| {
                entry.reviews.second_opinion = base.reviews.second_opinion.clone();
            },
        },
    ];

    let plan = varied_plan();
    let baseline =
        originals_of(&plan, &varied_started_for(&plan)).expect("the varied record is complete");
    for SlotCase {
        label,
        slot,
        mutate,
        restore,
    } in cases
    {
        let mut started = varied_started_for(&plan);
        mutate(&mut started);
        let moved = originals_of(&plan, &started)
            .unwrap_or_else(|error| panic!("the {label} case must still build: {error}"));
        assert_eq!(moved.len(), baseline.len(), "{label}");

        let entry = &moved.entries()[slot];
        let base = &baseline.entries()[slot];
        assert_ne!(
            entry, base,
            "moving {label} left entry {slot} exactly as it was, so that component is not \
             read from the run record"
        );
        let mut restored = entry.clone();
        restore(&mut restored, base);
        assert_eq!(
            &restored, base,
            "moving {label} moved something else in entry {slot} too, so the recorded value \
             reaches a component it does not belong to"
        );

        for (index, (other, base_other)) in
            moved.entries().iter().zip(baseline.entries()).enumerate()
        {
            if index == slot {
                continue;
            }
            assert_eq!(
                other, base_other,
                "moving {label} moved entry {index} as well"
            );
        }
    }
}

#[test]
fn the_fixtures_give_every_binding_component_its_own_literal() {
    let plan = varied_plan();
    let started = varied_started_for(&plan);
    let reviews = started
        .reviews
        .as_ref()
        .expect("the varied record's review plan");

    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    let mut record = |label: String, value: &str| {
        if let Some(first) = seen.insert(value.to_owned(), label.clone()) {
            panic!(
                "the varied fixture gives `{value}` to both {first} and {label}; a component \
                 read from either where it meant the other would still look right"
            );
        }
    };

    for chain in &started.chains {
        let task = &chain.task;
        for binding in chain
            .bindings
            .as_ref()
            .expect("the varied fixture records bindings")
        {
            let tier = binding.tier;
            record(
                format!("chain `{task}`'s {tier} rung agent"),
                &binding.agent,
            );
            record(
                format!("chain `{task}`'s {tier} rung model"),
                &binding.model,
            );
        }
    }
    for (what, binding) in [
        ("the primary reviewer", reviews.primary.as_ref()),
        ("the alternative reviewer", reviews.alternative.as_ref()),
    ] {
        let binding = binding.expect("the varied fixture records the run-level reviewers");
        record(format!("{what}'s agent"), &binding.agent);
        record(format!("{what}'s model"), &binding.model);
    }
    for (index, slot) in reviews.second_opinion.iter().enumerate() {
        let Some(binding) = slot.as_ref() else {
            continue;
        };
        let task = plan.tasks[index].id.as_str();
        record(format!("`{task}`'s second-opinion agent"), &binding.agent);
        record(format!("`{task}`'s second-opinion model"), &binding.model);
    }

    assert_eq!(
        seen.len(),
        20,
        "six recorded rungs, two run-level reviewers and two occupied second-opinion slots, \
         each contributing an agent and a model"
    );
}
