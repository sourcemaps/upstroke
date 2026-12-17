#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

type BreakRecord = fn(&mut RunStarted);

#[test]
fn the_reserved_namespace_covers_every_id_the_repair_generator_can_emit() {
    for index in [0u32, 1, 9, 99, 999, 1000, 9999, 10_000, u32::MAX] {
        for root in ["a", "alpha", "0001", "x-1", "merge-fix-0001-alpha"] {
            let id = repair_display_id(index, &TaskId::from(root));
            assert!(
                is_reserved_display_id(&id),
                "the generator emitted `{id}`, which the refusal does not reserve"
            );
        }
    }
    assert_eq!(
        repair_display_id(1, &TaskId::from("zeta")),
        "merge-fix-0001-zeta",
        "the shape the merge-queue decision records"
    );
    assert_eq!(
        repair_display_id(12_345, &TaskId::from("omega")),
        "merge-fix-12345-omega",
        "an index past the pad width widens rather than truncating"
    );

    for outside in [
        "alpha",
        "merge",
        "merge-fix",
        "merge-fix-",
        "merge-fix-001-a",
        "merge-fix-abcd-a",
        "merge-fix-0001a",
        "merge-fixed-0001-a",
        "x-merge-fix-0001-a",
        "mérge-fix-0001-a",
    ] {
        assert!(
            !is_reserved_display_id(outside),
            "`{outside}` is not an id the merge queue can generate"
        );
    }
    assert!(
        is_reserved_display_id("MERGE-FIX-0001-a"),
        "a reserved namespace is not escaped by shouting"
    );
}

#[test]
fn a_repair_id_is_its_prefix_its_index_and_the_root_display_id_itself() {
    const PREFIX: &str = "merge-fix-";
    const SEPARATOR: &str = "-";
    const PAD_WIDTH: usize = 4;

    for root in [
        "kestrel",
        "quartz",
        "0042",
        "-",
        "merge-fix-0042-kestrel",
        "Kestrel",
        "  quartz  ",
        "a-root-identifier-that-is-longer-than-thirty-two-bytes",
        "café-kestrel",
    ] {
        for index in [0u32, 1, 4_242, 9_999, 10_000, u32::MAX] {
            let id = repair_display_id(index, &TaskId::from(root));

            let framed = id
                .strip_prefix(PREFIX)
                .unwrap_or_else(|| panic!("`{id}` does not open with `{PREFIX}`"));
            let digits = framed.bytes().take_while(u8::is_ascii_digit).count();
            let (rendered, tail) = framed.split_at(digits);
            assert_eq!(
                rendered.parse::<u32>().ok(),
                Some(index),
                "`{id}` does not carry lineage index {index}"
            );
            assert_eq!(
                rendered.len(),
                index.to_string().len().max(PAD_WIDTH),
                "`{id}` renders its index at neither {PAD_WIDTH} padded digits nor its own width"
            );
            let suffix = tail.strip_prefix(SEPARATOR).unwrap_or_else(|| {
                panic!("`{id}` does not part its index from its root with `{SEPARATOR}`")
            });

            assert_eq!(
                suffix, root,
                "`{id}` was generated for root `{root}` and does not end in it"
            );
        }
    }
}

#[test]
fn an_original_may_not_take_a_reserved_repair_id() {
    const RESERVED: &str = "merge-fix-0001-alpha";

    let plan = plan_of(vec![task("alpha", &[]), task(RESERVED, &[])]);
    let refusal = originals_of(&plan, &started_for(&plan))
        .expect_err("the reserved namespace belongs to the merge queue");
    assert_eq!(
        refusal,
        RegistryError::ReservedDisplayId {
            id: RESERVED.to_owned()
        }
    );
    assert!(refusal.to_string().contains(RESERVED));
}

#[test]
fn a_duplicate_display_id_is_refused() {
    let plan = plan_of(vec![task("alpha", &[]), task("alpha", &[])]);
    assert_eq!(
        originals_of(&plan, &started_for(&plan)),
        Err(RegistryError::DuplicateDisplayId {
            id: "alpha".to_owned()
        })
    );
}

#[test]
fn an_unknown_dependency_is_refused() {
    let plan = plan_of(vec![task("alpha", &["ghost"])]);
    assert_eq!(
        originals_of(&plan, &started_for(&plan)),
        Err(RegistryError::UnknownDependency {
            task: "alpha".to_owned(),
            dep: "ghost".to_owned(),
        })
    );
}

#[test]
fn an_incomplete_run_record_cannot_authenticate_a_registry() {
    let cases: [(&str, BreakRecord); 6] = [
        ("effort policy", |started| started.effort_policy = None),
        ("review plan", |started| started.reviews = None),
        ("reviews.enabled marker", |started| {
            started.reviews.as_mut().expect("reviews").enabled = None;
        }),
        ("reviews.alternative_available marker", |started| {
            started
                .reviews
                .as_mut()
                .expect("reviews")
                .alternative_available = None;
        }),
        ("per-pass review timeout", |started| {
            started.reviews.as_mut().expect("reviews").pass_timeout_secs = None;
        }),
        ("resolved rung bindings", |started| {
            started.chains[0].bindings = None;
        }),
    ];
    for (field, break_it) in cases {
        let plan = sample_plan();
        let mut started = started_for(&plan);
        break_it(&mut started);
        assert_eq!(
            originals_of(&plan, &started),
            Err(RegistryError::IncompleteRunRecord { field }),
            "a record missing its {field} must refuse rather than default"
        );
    }
}

#[test]
fn a_record_that_does_not_describe_the_frozen_plan_is_refused() {
    let cases: [(BreakRecord, RegistryError); 6] = [
        (
            |started| started.chains[0].task = "ghost".to_owned(),
            RegistryError::ChainWithoutTask {
                task: "ghost".to_owned(),
            },
        ),
        (
            |started| started.chains[1].task = "zeta".to_owned(),
            RegistryError::DuplicateChain {
                task: "zeta".to_owned(),
            },
        ),
        (
            |started| {
                started.chains.pop();
            },
            RegistryError::TaskWithoutChain {
                task: "mid".to_owned(),
            },
        ),
        (
            |started| {
                started.chains[0].tiers.clear();
                started.chains[0].bindings = Some(Vec::new());
            },
            RegistryError::EmptyLadder {
                task: "zeta".to_owned(),
            },
        ),
        (
            |started| started.chains[0].attempts_per = 0,
            RegistryError::ZeroAttempts {
                task: "zeta".to_owned(),
            },
        ),
        (
            |started| {
                started.chains[0].bindings.as_mut().expect("bindings").pop();
            },
            RegistryError::BindingCount {
                task: "zeta".to_owned(),
                bindings: 1,
                tiers: 2,
            },
        ),
    ];
    for (break_it, expected) in cases {
        let plan = sample_plan();
        let mut started = started_for(&plan);
        break_it(&mut started);
        assert_eq!(originals_of(&plan, &started), Err(expected));
    }

    let plan = sample_plan();
    let mut started = started_for(&plan);
    started.chains[0].bindings.as_mut().expect("bindings")[0].tier = Tier::Frontier;
    assert_eq!(
        originals_of(&plan, &started),
        Err(RegistryError::BindingTier {
            task: "zeta".to_owned(),
            tier: Tier::Small,
            binding: Tier::Frontier,
        })
    );

    let plan = sample_plan();
    let mut started = started_for(&plan);
    started
        .reviews
        .as_mut()
        .expect("reviews")
        .second_opinion
        .pop();
    assert_eq!(
        originals_of(&plan, &started),
        Err(RegistryError::ReviewAlignment {
            recorded: 2,
            tasks: 3
        })
    );
}
