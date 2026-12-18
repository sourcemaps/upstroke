#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeSet;

use super::*;

type MoveInput = fn(&mut Plan, &mut RunStarted, &mut Vec<String>);

type MoveField = fn(&mut TaskEntry);

const SAMPLE_DIGEST: &str =
    "sha256:4a08825ac234223cb53bd79736f240f8869369d4c07c3eeced3760632d594eb6";

const SAMPLE_CANONICAL_BYTES: usize = 2522;

#[test]
fn the_registry_digest_is_its_frozen_vector() {
    let plan = sample_plan();
    let registry = registry_of(&plan);
    assert_eq!(
        registry.digest(),
        SAMPLE_DIGEST,
        "the canonical serialization is frozen; a recorded digest outlives this binary"
    );
    assert_eq!(
        registry.canonical_bytes().len(),
        SAMPLE_CANONICAL_BYTES,
        "the digest is taken over a different number of bytes than the frozen encoding"
    );
    assert_eq!(registry_of(&sample_plan()).digest(), SAMPLE_DIGEST);
    assert_eq!(registry.digest().len(), "sha256:".len() + 64);
}

#[test]
fn a_record_that_names_no_probed_agents_derives_an_empty_allow_list() {
    let plan = sample_plan();
    let started = started_for(&plan);
    let legacy = TaskRegistry::originals(&plan, &started).expect("the sample record is complete");

    for entry in legacy.entries() {
        assert!(
            entry.allowed_agents.is_empty(),
            "`{}` took an allow-list from a record that has no place to record one",
            entry.display_id
        );
    }
    assert_eq!(
        legacy,
        TaskRegistry::originals_with_agents(&plan, &started, &[])
            .expect("the sample record is complete"),
        "the two-argument derivation must be the no-agents case of the three-argument one, \
         not a second derivation that could drift from it"
    );
    assert_ne!(legacy.digest(), SAMPLE_DIGEST);
}

#[test]
fn a_digest_mismatch_is_refused_and_a_match_is_not() {
    let registry = registry_of(&sample_plan());
    let recorded = registry.digest();
    assert_eq!(registry.verify_digest(&recorded), Ok(()));

    let mut moved = sample_plan();
    moved.tasks[0].body.push('!');
    let rebuilt = registry_of(&moved);
    assert_eq!(
        rebuilt.verify_digest(&recorded),
        Err(RegistryError::DigestMismatch {
            expected: recorded,
            actual: rebuilt.digest(),
        })
    );
}

#[test]
fn the_digest_covers_every_field_it_authenticates() {
    let cases: [(&str, MoveInput); 30] = [
        ("display id", |plan, started, _| {
            plan.tasks[0].id = TaskId::from("zeta-renamed");
            plan.tasks[2].depends_on[1] = TaskId::from("zeta-renamed");
            started.chains[0].task = "zeta-renamed".to_owned();
        }),
        ("kind", |plan, _, _| plan.tasks[0].kind = TaskKind::Docs),
        ("title", |plan, _, _| plan.tasks[0].title.push('!')),
        ("body", |plan, _, _| plan.tasks[0].body.push('!')),
        ("acceptance", |plan, _, _| {
            plan.tasks[0].acceptance.push("more".to_owned());
        }),
        ("path hints", |plan, _, _| {
            plan.tasks[0].path_hints.push("src/extra.rs".to_owned());
        }),
        ("suggested tier", |plan, _, _| {
            plan.tasks[0].suggested_tier = Some(Tier::Frontier);
        }),
        ("suggested tier absent", |plan, _, _| {
            plan.tasks[0].suggested_tier = None;
        }),
        ("min tier", |plan, _, _| {
            plan.tasks[0].min_tier = Some(Tier::Mid);
        }),
        ("artifacts in", |plan, _, _| {
            plan.tasks[0].artifacts_in.push(ArtifactId::from("extra"));
        }),
        ("artifacts out", |plan, _, _| {
            plan.tasks[0].artifacts_out.push(ArtifactId::from("extra"));
        }),
        ("dependencies", |plan, _, _| {
            plan.tasks[0].depends_on.clear();
        }),
        ("dependency order", |plan, _, _| {
            plan.tasks[2].depends_on.swap(0, 1);
        }),
        ("plan order", |plan, started, _| {
            plan.tasks.swap(0, 1);
            started.chains.swap(0, 1);
        }),
        ("chain tiers", |_, started, _| {
            started.chains[0].tiers[1] = Tier::Frontier;
            started.chains[0].bindings.as_mut().expect("bindings")[1].tier = Tier::Frontier;
        }),
        ("attempts per rung", |_, started, _| {
            started.chains[0].attempts_per = 3;
        }),
        ("rung agent", |_, started, _| {
            started.chains[0].bindings.as_mut().expect("bindings")[0].agent = "copilot".to_owned();
        }),
        ("rung model", |_, started, _| {
            started.chains[0].bindings.as_mut().expect("bindings")[0].model =
                "claude-sonnet-5".to_owned();
        }),
        ("rung pin", |_, started, _| {
            started.chains[0].bindings.as_mut().expect("bindings")[0].pinned = true;
        }),
        ("effort policy", |_, started, _| {
            started
                .effort_policy
                .as_mut()
                .expect("effort policy")
                .frontier = Effort::Max;
        }),
        ("review pass timeout", |_, started, _| {
            started.reviews.as_mut().expect("reviews").pass_timeout_secs = Some(60);
        }),
        ("primary reviewer", |_, started, _| {
            started.reviews.as_mut().expect("reviews").primary =
                Some(PassBinding::new("copilot", "gpt-5.6"));
        }),
        ("alternative reviewer", |_, started, _| {
            started.reviews.as_mut().expect("reviews").alternative = None;
        }),
        ("alternative available marker", |_, started, _| {
            started
                .reviews
                .as_mut()
                .expect("reviews")
                .alternative_available = Some(false);
        }),
        ("reviews enabled marker", |_, started, _| {
            started.reviews.as_mut().expect("reviews").enabled = Some(false);
        }),
        ("second opinion slot", |_, started, _| {
            started.reviews.as_mut().expect("reviews").second_opinion[1] = None;
        }),
        ("probed agent value", |_, _, agents| agents[1].push('!')),
        ("probed agent count", |_, _, agents| {
            agents.push("gemini".to_owned());
        }),
        ("probed agent order", |_, _, agents| agents.swap(0, 1)),
        ("probed agents absent", |_, _, agents| agents.clear()),
    ];

    let baseline = registry_of(&sample_plan()).digest();
    let mut digests: BTreeSet<String> = BTreeSet::new();
    digests.insert(baseline.clone());
    for (label, mutate) in cases {
        let mut plan = sample_plan();
        let mut started = started_for(&plan);
        let mut agents = sample_agents();
        mutate(&mut plan, &mut started, &mut agents);
        let digest = TaskRegistry::originals_with_agents(&plan, &started, &agents)
            .unwrap_or_else(|error| panic!("the {label} case must still build: {error}"))
            .digest();
        assert_ne!(
            digest, baseline,
            "changing the {label} left the digest where it was, so the digest does not \
             authenticate it"
        );
        assert!(
            digests.insert(digest),
            "the {label} case collided with another mutation's digest"
        );
    }
    assert_eq!(digests.len(), cases.len() + 1);
}

#[test]
fn changing_one_entry_field_alone_changes_the_canonical_bytes() {
    const MOVED: usize = 2;
    let cases: [(&str, MoveField); 64] = [
        ("key", |entry| entry.key = TaskKey(7)),
        ("display id", |entry| {
            entry.display_id = TaskId::from("zeta-renamed");
        }),
        ("origin", |entry| entry.origin = Origin::MergeRepair),
        ("lineage present", |entry| {
            entry.lineage = Some(Lineage {
                root: TaskKey(1),
                parent: TaskKey(2),
                index: 4,
            });
        }),
        ("lineage root", |entry| {
            entry.lineage = Some(Lineage {
                root: TaskKey(2),
                parent: TaskKey(2),
                index: 4,
            });
        }),
        ("lineage parent", |entry| {
            entry.lineage = Some(Lineage {
                root: TaskKey(1),
                parent: TaskKey(0),
                index: 4,
            });
        }),
        ("lineage index", |entry| {
            entry.lineage = Some(Lineage {
                root: TaskKey(1),
                parent: TaskKey(2),
                index: 5,
            });
        }),
        ("kind", |entry| entry.spec.kind = TaskKind::Docs),
        ("title", |entry| entry.spec.title.push('!')),
        ("body", |entry| entry.spec.body.push('!')),
        ("acceptance value", |entry| {
            entry.spec.acceptance[0].push('!')
        }),
        ("acceptance count", |entry| {
            entry.spec.acceptance.push("more".to_owned());
        }),
        ("acceptance order", |entry| entry.spec.acceptance.swap(0, 1)),
        ("path hint value", |entry| {
            entry.spec.path_hints[0].push('!')
        }),
        ("path hint count", |entry| {
            entry.spec.path_hints.push("src/extra.rs".to_owned());
        }),
        ("path hint order", |entry| entry.spec.path_hints.swap(0, 1)),
        ("suggested tier", |entry| {
            entry.spec.suggested_tier = Some(Tier::Frontier);
        }),
        ("suggested tier absent", |entry| {
            entry.spec.suggested_tier = None;
        }),
        ("min tier", |entry| entry.spec.min_tier = Some(Tier::Mid)),
        ("min tier absent", |entry| entry.spec.min_tier = None),
        ("artifacts in", |entry| {
            entry.spec.artifacts_in.push(ArtifactId::from("extra"));
        }),
        ("artifacts out", |entry| {
            entry.spec.artifacts_out.push(ArtifactId::from("extra"));
        }),
        ("dependency key", |entry| entry.deps[0] = TaskKey(2)),
        ("dependency count", |entry| entry.deps.push(TaskKey(2))),
        ("dependency key order", |entry| entry.deps.swap(0, 1)),
        ("display dependency", |entry| {
            entry.display_deps[0] = TaskId::from("mid");
        }),
        ("display dependency count", |entry| {
            entry.display_deps.push(TaskId::from("mid"));
        }),
        ("display dependency order", |entry| {
            entry.display_deps.swap(0, 1);
        }),
        ("ladder tier", |entry| {
            entry.ladder.tiers[1] = Tier::Frontier;
        }),
        ("ladder tier count", |entry| {
            entry.ladder.tiers.push(Tier::Frontier);
        }),
        ("ladder tier order", |entry| entry.ladder.tiers.swap(0, 1)),
        ("attempts per rung", |entry| entry.ladder.attempts_per = 3),
        ("rung tier", |entry| {
            entry.ladder.rungs[0].tier = Tier::Frontier;
        }),
        ("rung agent", |entry| {
            entry.ladder.rungs[0].agent = "copilot".to_owned();
        }),
        ("rung model", |entry| {
            entry.ladder.rungs[0].model = "claude-sonnet-5".to_owned();
        }),
        ("rung pin", |entry| entry.ladder.rungs[0].pinned = true),
        ("rung count", |entry| {
            entry.ladder.rungs.push(FrozenRung {
                tier: Tier::Frontier,
                agent: "codex".to_owned(),
                model: "gpt-5.6-sol".to_owned(),
                pinned: true,
            });
        }),
        ("rung order", |entry| entry.ladder.rungs.swap(0, 1)),
        ("ladder floor", |entry| entry.ladder.floor = Some(Tier::Mid)),
        ("ladder floor absent", |entry| entry.ladder.floor = None),
        ("ladder ceiling", |entry| {
            entry.ladder.ceiling = Some(Tier::Frontier);
        }),
        ("ladder ceiling absent", |entry| entry.ladder.ceiling = None),
        ("effort small", |entry| {
            entry.ladder.effort.small = Effort::High;
        }),
        ("effort mid", |entry| entry.ladder.effort.mid = Effort::Max),
        ("effort frontier", |entry| {
            entry.ladder.effort.frontier = Effort::Low;
        }),
        ("effort review", |entry| {
            entry.ladder.effort.review = Effort::Max;
        }),
        ("admission", |entry| {
            entry.ladder.admission = Admission::HumanBinding {
                options: Vec::new(),
            };
        }),
        ("admission options", |entry| {
            entry.ladder.admission = Admission::HumanBinding {
                options: vec!["small/claude-haiku-4-5".to_owned()],
            };
        }),
        ("reviews enabled", |entry| entry.reviews.enabled = false),
        ("reviews alternative available", |entry| {
            entry.reviews.alternative_available = false;
        }),
        ("review pass timeout", |entry| {
            entry.reviews.pass_timeout_secs = 60;
        }),
        ("primary reviewer agent", |entry| {
            entry.reviews.primary = Some(PassBinding::new("copilot", "claude-opus-5"));
        }),
        ("primary reviewer model", |entry| {
            entry.reviews.primary = Some(PassBinding::new("claude-code", "gpt-5.6"));
        }),
        ("primary reviewer absent", |entry| {
            entry.reviews.primary = None;
        }),
        ("alternative reviewer agent", |entry| {
            entry.reviews.alternative = Some(PassBinding::new("claude-code", "gpt-5.6"));
        }),
        ("alternative reviewer model", |entry| {
            entry.reviews.alternative = Some(PassBinding::new("copilot", "gpt-5.6-sol"));
        }),
        ("alternative reviewer absent", |entry| {
            entry.reviews.alternative = None;
        }),
        ("second opinion present", |entry| {
            entry.reviews.second_opinion = Some(PassBinding::new("copilot", "gpt-5.6"));
        }),
        ("second opinion agent", |entry| {
            entry.reviews.second_opinion = Some(PassBinding::new("claude-code", "gpt-5.6"));
        }),
        ("second opinion model", |entry| {
            entry.reviews.second_opinion = Some(PassBinding::new("copilot", "claude-opus-5"));
        }),
        ("allowed agent value", |entry| {
            entry.allowed_agents[1].push('!');
        }),
        ("allowed agent count", |entry| {
            entry.allowed_agents.push("gemini".to_owned());
        }),
        ("allowed agent order", |entry| {
            entry.allowed_agents.swap(0, 1);
        }),
        ("allowed agents absent", |entry| {
            entry.allowed_agents.clear();
        }),
    ];

    let baseline = registry_of(&sample_plan());
    let baseline_bytes = baseline.canonical_bytes();
    let mut encodings: BTreeSet<Vec<u8>> = BTreeSet::new();
    encodings.insert(baseline_bytes.clone());
    for (label, mutate) in cases {
        let mut registry = registry_of(&sample_plan());
        mutate(&mut registry.entries[MOVED]);

        assert_ne!(
            registry.entries[MOVED], baseline.entries[MOVED],
            "the {label} case left the entry as it found it, so it tests nothing"
        );
        assert_eq!(
            registry.entries[..MOVED],
            baseline.entries[..MOVED],
            "{label}"
        );
        assert_eq!(
            registry.entries[MOVED + 1..],
            baseline.entries[MOVED + 1..],
            "{label}"
        );

        let bytes = registry.canonical_bytes();
        assert_ne!(
            bytes, baseline_bytes,
            "changing the {label} alone left the canonical bytes where they were, so the \
             digest does not authenticate it"
        );
        assert_ne!(registry.digest(), baseline.digest(), "{label}");
        assert!(
            encodings.insert(bytes),
            "the {label} case encodes to bytes another case already reached"
        );
    }
    assert_eq!(encodings.len(), cases.len() + 1);
}

#[test]
fn the_canonical_encoding_cannot_shift_text_between_adjacent_fields() {
    fn adjacent(title: &str, body: &str) -> Plan {
        let mut plan = sample_plan();
        plan.tasks[0].title = title.to_owned();
        plan.tasks[0].body = body.to_owned();
        plan
    }

    for [left_title, left_body, right_title, right_body] in [
        ["ab", "c", "a", "bc"],
        ["a;", "b", "a", ";b"],
        ["é;", "b", "é", ";b"],
        ["a:", "b", "a", ":b"],
        ["x2:;", "y", "x", "2:;y"],
    ] {
        assert_eq!(
            format!("{left_title}{left_body}"),
            format!("{right_title}{right_body}"),
            "the pair must be one run of text split two ways, or it proves nothing"
        );
        let left = registry_of(&adjacent(left_title, left_body));
        let right = registry_of(&adjacent(right_title, right_body));
        assert_ne!(
            left.canonical_bytes(),
            right.canonical_bytes(),
            "`{left_title}`/`{left_body}` and `{right_title}`/`{right_body}` encode alike, so \
             text can be shifted between adjacent fields"
        );
        assert_ne!(left.digest(), right.digest());
    }

    let bytes = registry_of(&adjacent("é", "b")).canonical_bytes();
    assert!(
        bytes.windows(5).any(|window| window == "2:é;".as_bytes()),
        "the length prefix counts bytes"
    );
}
