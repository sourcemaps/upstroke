#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

type BreakRunner = fn(&mut RunnerPolicy);

type BreakLadder = fn(&mut FrozenLadder);

type BreakFrozenInputs = fn(&mut Plan, &mut ChainSummary);

type BreakSpawn = fn(&mut FrozenSpawn);

fn bindings_for(tiers: &[Tier]) -> Vec<BindingSummary> {
    tiers
        .iter()
        .map(|tier| BindingSummary {
            tier: *tier,
            agent: format!("zeta-{tier}-agent"),
            model: format!("zeta-{tier}-model"),
            pinned: *tier == Tier::Frontier,
        })
        .collect()
}

fn run_started_with_ladder(
    mut record: RunStarted4,
    break_it: BreakFrozenInputs,
) -> (FrozenInputs, TopologyEvent) {
    let mut plan = plan();
    let chain = record
        .chains
        .iter_mut()
        .find(|chain| chain.task == "zeta")
        .expect("zeta's chain");
    break_it(&mut plan, chain);

    let digest = TaskRegistry::originals_with_agents(
        &plan,
        &record.registry_record(),
        &record.probed_agents,
    )
    .expect("the derivation accepts every ladder in this table")
    .digest();
    (
        FrozenInputs {
            plan,
            normalized_plan_digest: NORMALIZED_DIGEST.to_owned(),
        },
        ev(TopologyEventBody::RunStarted {
            data: Box::new(RunStarted4 {
                registry_digest: digest,
                ..record
            }),
        }),
    )
}

#[test]
fn a_topology_log_is_folded_from_its_run_started_and_from_nothing_else() {
    let fold = TopologyFold::new(inputs());
    let mut refused = 0;
    for event in every_kind() {
        if matches!(event.body, TopologyEventBody::RunStarted { .. }) {
            accepts(&fold, &event);
            continue;
        }
        assert_eq!(
            refuse(&fold, &event),
            FoldError::NotStarted {
                kind: event.body.kind()
            },
            "`{}` was folded into a run that has not started",
            event.body.kind()
        );
        refused += 1;
    }
    assert_eq!(
        refused,
        TOPOLOGY_EVENT_KINDS.len() - 1,
        "every kind but `run_started` has to be refused before a run starts"
    );
}

#[test]
fn a_run_begins_once_and_says_it_is_a_topology_run() {
    let fold = started();
    assert_eq!(
        refuse(&fold, &run_started_event()),
        FoldError::AlreadyStarted
    );

    for schema in [0, 1, 2, 3, 5, 99] {
        let event = ev(TopologyEventBody::RunStarted {
            data: Box::new(RunStarted4 {
                schema,
                ..run_started()
            }),
        });
        assert_eq!(
            refuse(&TopologyFold::new(inputs()), &event),
            FoldError::NotTopologySchema { schema }
        );
    }
}

#[test]
fn a_run_recorded_under_an_earlier_path_policy_is_refused_rather_than_replayed_under_this_one() {
    let under = |version: PathPolicyVersion| {
        ev(TopologyEventBody::RunStarted {
            data: Box::new(RunStarted4 {
                path_policy: PathPolicy {
                    version,
                    ..path_policy()
                },
                ..run_started()
            }),
        })
    };

    accepts(&TopologyFold::new(inputs()), &under(PathPolicyVersion::V2));

    let error = refuse(&TopologyFold::new(inputs()), &under(PathPolicyVersion::V1));
    let FoldError::InconsistentRecord { kind, detail } = &error else {
        panic!("a `v1` run was refused as {error} rather than as an inconsistent record");
    };
    assert_eq!(*kind, "run_started");
    for phrase in [
        "it freezes path policy `v1`",
        "derives dispatch regions under path policy `v2`",
        "cannot be replayed here",
    ] {
        assert!(
            detail.contains(phrase),
            "the refusal does not say `{phrase}`: {detail}"
        );
    }
}

#[test]
fn a_run_started_carries_a_runner_record_that_could_be_re_established() {
    let mut runner = container_runner();
    if let Some(image) = runner.image.as_mut() {
        image.digest = None;
    }
    accepts(
        &TopologyFold::new(inputs()),
        &ev(TopologyEventBody::RunStarted {
            data: Box::new(RunStarted4 {
                runner,
                ..run_started()
            }),
        }),
    );

    let cases: [(&str, BreakRunner); 5] = [
        ("contract does not match kind", |runner| {
            runner.policy = RunnerContract::HostV1;
        }),
        ("container without an image", |runner| {
            runner.image = None;
        }),
        ("image without a reference", |runner| {
            if let Some(image) = runner.image.as_mut() {
                image.reference = String::new();
            }
        }),
        ("container without credential volumes", |runner| {
            runner.credential_volumes = None;
        }),
        ("host carrying container fields", |runner| {
            runner.kind = RunnerKind::Host;
            runner.policy = RunnerContract::HostV1;
        }),
    ];
    let mut messages: BTreeSet<String> = BTreeSet::new();
    for (label, break_it) in cases {
        let mut runner = container_runner();
        break_it(&mut runner);
        let event = ev(TopologyEventBody::RunStarted {
            data: Box::new(RunStarted4 {
                runner,
                ..run_started()
            }),
        });
        let error = refuse(&TopologyFold::new(inputs()), &event);
        let FoldError::IncompleteRunner { defect } = error else {
            panic!("the {label} case was refused for another reason: {error}");
        };
        assert!(
            messages.insert(defect.clone()),
            "the {label} case reports what another case reports: {defect}"
        );
    }
}

#[test]
fn a_run_started_freezes_an_entitlement_that_admits_work() {
    let frozen = run_started().limits;
    let with_limits = |limits: TopologyLimits| {
        ev(TopologyEventBody::RunStarted {
            data: Box::new(RunStarted4 {
                limits,
                ..run_started()
            }),
        })
    };

    assert_eq!(
        refuse(
            &TopologyFold::new(inputs()),
            &with_limits(TopologyLimits {
                max_parallel: 0,
                ..frozen
            })
        ),
        FoldError::UnusableLimit {
            limit: "max_parallel",
            value: 0,
        }
    );

    // The refusal is of an entitlement that admits nothing, not of the digit
    // zero: `max_parallel` is the only limit with an unfoldable value. Measured
    // on this fixture, a run started at each of the three below is
    // `structurally_admissible` and derives `NotEnding`, because the other two
    // limits gate a branch that still answers at zero -- every outage parks
    // rather than defers, and a rejection must spawn a repair reporting the
    // same zero.
    for (label, limits) in [
        (
            "one task at a time",
            TopologyLimits {
                max_parallel: 1,
                ..frozen
            },
        ),
        (
            "no automatic deferral",
            TopologyLimits {
                max_defers: 0,
                ..frozen
            },
        ),
        (
            "no automatic repair",
            TopologyLimits {
                max_merge_repairs: 0,
                ..frozen
            },
        ),
    ] {
        let mut fold = TopologyFold::new(inputs());
        apply(&mut fold, &with_limits(limits));
        assert!(
            fold.structurally_admissible(),
            "a run recording {label} admits work"
        );
        assert_eq!(
            fold.derived_outcome(),
            DerivedOutcome::NotEnding,
            "a run recording {label} has an outcome to derive"
        );
    }
}

#[test]
fn a_resume_that_established_a_different_runner_is_refused_field_by_field() {
    let fold = started();
    accepts(&fold, &resume(container_runner()));

    let cases: [(&str, &str, BreakRunner); 7] = [
        ("kind", "runner kind", |runner| {
            runner.kind = RunnerKind::Host;
        }),
        ("policy", "runner policy", |runner| {
            runner.policy = RunnerContract::HostV1;
        }),
        ("image presence", "presence of an image record", |runner| {
            runner.image = None;
        }),
        ("image reference", "image reference", |runner| {
            if let Some(image) = runner.image.as_mut() {
                image.reference = "ghcr.io/example/other:2.1".to_owned();
            }
        }),
        ("image id", "image id", |runner| {
            if let Some(image) = runner.image.as_mut() {
                image.id =
                    "sha256:3333333333333333333333333333333333333333333333333333333333333333"
                        .to_owned();
            }
        }),
        ("image digest", "image digest", |runner| {
            if let Some(image) = runner.image.as_mut() {
                image.digest = None;
            }
        }),
        ("credential volumes", "credential volume set", |runner| {
            if let Some(volumes) = runner.credential_volumes.as_mut() {
                volumes.insert("copilot".to_owned(), "upstroke-creds-copilot".to_owned());
            }
        }),
    ];
    for (label, field, break_it) in cases {
        let mut runner = container_runner();
        break_it(&mut runner);
        assert_eq!(
            refuse(&fold, &resume(runner)),
            FoldError::RunnerMoved {
                field: field.to_owned()
            },
            "the {label} case"
        );
    }

    let mut reordered = container_runner();
    if let Some(volumes) = reordered.credential_volumes.as_mut() {
        let entries: Vec<(String, String)> = volumes.clone().into_iter().rev().collect();
        *volumes = entries.into_iter().collect();
    }
    accepts(&fold, &resume(reordered));
}

#[test]
fn a_resume_is_compared_with_run_started_by_value_and_by_agent() {
    let mut fold = started();
    accepts(&fold, &resume(container_runner()));

    let renamed = || {
        let mut runner = container_runner();
        if let Some(volumes) = runner.credential_volumes.as_mut() {
            volumes.insert(
                "claude-code".to_owned(),
                "upstroke-creds-renamed".to_owned(),
            );
        }
        runner
    };
    let swapped = || {
        let mut runner = container_runner();
        if let Some(volumes) = runner.credential_volumes.as_mut() {
            volumes.insert("claude-code".to_owned(), "upstroke-creds-codex".to_owned());
            volumes.insert(
                "  Codex-CLI  ".to_owned(),
                "upstroke-creds-Ünicode".to_owned(),
            );
        }
        runner
    };
    for (label, runner) in [
        ("a renamed volume", renamed()),
        ("swapped volumes", swapped()),
    ] {
        let original = container_runner()
            .credential_volumes
            .expect("the fixture mounts credentials");
        let moved = runner
            .credential_volumes
            .clone()
            .expect("the fixture mounts credentials");
        assert_eq!(
            moved.len(),
            original.len(),
            "{label} changed the cardinality"
        );
        assert_eq!(
            moved.keys().collect::<Vec<_>>(),
            original.keys().collect::<Vec<_>>(),
            "{label} changed the agent set"
        );
        assert!(
            matches!(
                refuse(&fold, &resume(runner)),
                FoldError::RunnerMoved { .. }
            ),
            "{label} re-established a runner the run never started with"
        );
    }

    apply(&mut fold, &resume(container_runner()));
    assert_eq!(fold.epoch(), Some(Epoch(1)));
    apply(&mut fold, &resume(container_runner()));
    assert_eq!(fold.epoch(), Some(Epoch(2)));
    assert!(matches!(
        refuse(&fold, &resume(renamed())),
        FoldError::RunnerMoved { .. }
    ));
    accepts(&fold, &resume(container_runner()));
    assert_eq!(
        fold.started().expect("started").runner,
        container_runner(),
        "the stored runner record is the one run_started froze"
    );
}

#[test]
fn both_recorded_digests_are_checked_against_the_frozen_inputs() {
    let moved_plan = ev(TopologyEventBody::RunStarted {
        data: Box::new(RunStarted4 {
            normalized_plan_digest: "sha256:0".to_owned() + &"1".repeat(63),
            ..run_started()
        }),
    });
    assert_eq!(
        refuse(&TopologyFold::new(inputs()), &moved_plan),
        FoldError::DigestMismatch {
            what: "normalized plan",
            recorded: "sha256:0".to_owned() + &"1".repeat(63),
            actual: NORMALIZED_DIGEST.to_owned(),
        }
    );

    let moved_registry = ev(TopologyEventBody::RunStarted {
        data: Box::new(RunStarted4 {
            registry_digest: "sha256:2".to_owned() + &"3".repeat(63),
            ..run_started()
        }),
    });
    let error = refuse(&TopologyFold::new(inputs()), &moved_registry);
    assert_eq!(
        error,
        FoldError::DigestMismatch {
            what: "registry",
            recorded: "sha256:2".to_owned() + &"3".repeat(63),
            actual: registry_digest(),
        }
    );

    let mut moved = plan();
    moved.tasks[0].body.push('!');
    let elsewhere = TopologyFold::new(FrozenInputs {
        plan: moved,
        normalized_plan_digest: NORMALIZED_DIGEST.to_owned(),
    });
    assert!(matches!(
        refuse(&elsewhere, &run_started_event()),
        FoldError::DigestMismatch {
            what: "registry",
            ..
        }
    ));

    let probed_elsewhere = ev(TopologyEventBody::RunStarted {
        data: Box::new(RunStarted4 {
            probed_agents: vec!["codex".to_owned()],
            ..run_started()
        }),
    });
    assert!(matches!(
        refuse(&TopologyFold::new(inputs()), &probed_elsewhere),
        FoldError::DigestMismatch {
            what: "registry",
            ..
        }
    ));

    let nudge = |value: &str| {
        let mut moved = value.to_owned();
        let last = moved.pop().expect("a digest has characters");
        moved.push(if last == '0' { '1' } else { '0' });
        moved
    };
    assert_ne!(registry_digest(), NORMALIZED_DIGEST);
    for (what, event) in [
        (
            "normalized plan",
            ev(TopologyEventBody::RunStarted {
                data: Box::new(RunStarted4 {
                    normalized_plan_digest: nudge(NORMALIZED_DIGEST),
                    ..run_started()
                }),
            }),
        ),
        (
            "registry",
            ev(TopologyEventBody::RunStarted {
                data: Box::new(RunStarted4 {
                    registry_digest: nudge(&registry_digest()),
                    ..run_started()
                }),
            }),
        ),
    ] {
        let error = refuse(&TopologyFold::new(inputs()), &event);
        assert!(
            matches!(&error, FoldError::DigestMismatch { what: named, .. } if *named == what),
            "a {what} digest differing in its last character alone was authenticated: \
                 {error:?}"
        );
    }
}

#[test]
fn a_malformed_ladder_is_refused_before_it_is_stored() {
    let cases: [(&str, BreakFrozenInputs); 4] = [
        ("floor above ceiling", |plan, chain| {
            plan.tasks[ZETA.index()].min_tier = Some(Tier::Frontier);
            chain.tiers = vec![Tier::Small, Tier::Mid];
            chain.bindings = Some(bindings_for(&chain.tiers));
        }),
        (
            "a floor above the tier the chain starts at",
            |plan, chain| {
                plan.tasks[ZETA.index()].min_tier = Some(Tier::Mid);
                chain.tiers = vec![Tier::Small, Tier::Mid, Tier::Frontier];
                chain.bindings = Some(bindings_for(&chain.tiers));
            },
        ),
        ("tiers that do not escalate", |_, chain| {
            chain.tiers = vec![Tier::Mid, Tier::Small, Tier::Frontier];
            chain.bindings = Some(bindings_for(&chain.tiers));
        }),
        ("a repeated tier", |_, chain| {
            chain.tiers = vec![Tier::Mid, Tier::Mid];
            chain.bindings = Some(bindings_for(&chain.tiers));
        }),
    ];
    let mut defects: BTreeSet<String> = BTreeSet::new();
    for (label, break_it) in cases {
        let record = run_started();
        assert!(
            !record.chains.is_empty(),
            "the {label} case needs a nonempty chain vector"
        );
        let original = record.chains.as_ptr();
        let (inputs, event) = run_started_with_ladder(record, break_it);
        let TopologyEventBody::RunStarted { data } = &event.body else {
            panic!("the {label} case must build a `run_started` event");
        };
        assert!(
            std::ptr::eq(original, data.chains.as_ptr()),
            "the {label} case must reuse the original chains allocation"
        );
        let error = refuse(&TopologyFold::new(inputs), &event);
        let FoldError::MalformedLadder { key, defect } = error else {
            panic!("the {label} case was refused for another reason: {error}");
        };
        assert_eq!(key, ZETA.0, "the {label} case names the wrong task");
        assert!(
            defects.insert(defect.clone()),
            "the {label} case reports what another case reports: {defect}"
        );
    }

    let spawn_cases: [(&str, BreakLadder); 9] = [
        ("floor above ceiling", |ladder| {
            ladder.tiers = vec![Tier::Mid];
            ladder.rungs = rungs_for(&ladder.tiers);
            ladder.ceiling = Some(Tier::Mid);
            ladder.floor = Some(Tier::Frontier);
        }),
        // DESIGN §26: a repair's `mid` floor is a floor inside the frozen
        // constraints, so the repair's own first attempt may not run beneath
        // it. `TaskFold.rung` starts at 0 and `check_attempt_started`
        // validates the attempt against `rungs[0]`, so a `task_spawned` this
        // check let through is a repair running one tier below its floor.
        ("a floor above the tier the chain starts at", |ladder| {
            ladder.floor = Some(Tier::Frontier);
        }),
        ("tiers that do not escalate", |ladder| {
            ladder.tiers = vec![Tier::Frontier, Tier::Mid];
            ladder.rungs = rungs_for(&ladder.tiers);
            ladder.ceiling = Some(Tier::Frontier);
        }),
        ("a repeated tier", |ladder| {
            ladder.tiers = vec![Tier::Mid, Tier::Mid];
            ladder.rungs = rungs_for(&ladder.tiers);
            ladder.ceiling = Some(Tier::Mid);
        }),
        ("zero attempts per rung", |ladder| ladder.attempts_per = 0),
        ("a ceiling that is not the highest rung", |ladder| {
            ladder.ceiling = Some(Tier::Small);
        }),
        ("runnable with no rungs", |ladder| ladder.rungs.clear()),
        ("a human binding that already has rungs", |ladder| {
            ladder.admission = Admission::HumanBinding {
                options: vec!["  Codex-CLI  ".to_owned()],
            };
        }),
        ("a rung bound at another tier", |ladder| {
            ladder.rungs[0].tier = Tier::Small;
        }),
    ];
    let mut fold = started();
    merge_task(&mut fold, ALPHA, 0, 0);
    let mut spawn_defects: BTreeSet<String> = BTreeSet::new();
    for (label, break_it) in spawn_cases {
        let mut spawn = repair_spawn(TaskKey(3), ALPHA, ALPHA);
        break_it(&mut spawn.entry.ladder);
        let error = refuse(&fold, &spawn_event(spawn));
        let FoldError::MalformedLadder { key, defect } = error else {
            panic!("the {label} spawn case was refused for another reason: {error}");
        };
        assert_eq!(key, 3, "the {label} spawn case names the wrong task");
        assert!(
            spawn_defects.insert(defect.clone()),
            "the {label} spawn case reports what another reports: {defect}"
        );
    }

    let mut spawn = repair_spawn(TaskKey(3), ALPHA, ALPHA);
    clip_to_human_binding(&mut spawn, vec!["  Codex-CLI  ".to_owned()]);
    accepts(&fold, &spawn_event(spawn.clone()));
    clip_to_human_binding(&mut spawn, Vec::new());
    assert!(matches!(
        refuse(&fold, &spawn_event(spawn)),
        FoldError::MalformedLadder { key: 3, .. }
    ));
}

#[test]
fn a_registered_entry_is_the_entry_the_event_registers() {
    let mut fold = started();
    merge_task(&mut fold, ALPHA, 0, 0);
    accepts(&fold, &spawn_event(repair_spawn(TaskKey(3), ALPHA, ALPHA)));

    let cases: [(&str, BreakSpawn); 9] = [
        ("a key that is not the next dense index", |spawn| {
            spawn.key = TaskKey(4);
            spawn.entry.key = TaskKey(4);
        }),
        ("an entry that calls itself something else", |spawn| {
            spawn.entry.key = TaskKey(7);
        }),
        ("a display id another task already has", |spawn| {
            spawn.entry.display_id = TaskId::from("alpha");
        }),
        ("no lineage", |spawn| spawn.entry.lineage = None),
        ("a lineage root that refers forwards", |spawn| {
            spawn.entry.lineage = Some(Lineage {
                root: TaskKey(3),
                parent: ALPHA,
                index: 0,
            });
        }),
        ("a lineage parent that refers forwards", |spawn| {
            spawn.entry.lineage = Some(Lineage {
                root: ALPHA,
                parent: TaskKey(9),
                index: 0,
            });
        }),
        ("an allow-list the run never probed", |spawn| {
            spawn.entry.allowed_agents.push("smuggled-agent".to_owned());
        }),
        ("a dependency named as another task", |spawn| {
            spawn.entry.display_deps = vec![TaskId::from("zeta")];
        }),
        ("a dependency that is not merged", |spawn| {
            spawn.entry.deps = vec![ZETA];
            spawn.entry.display_deps = vec![TaskId::from("zeta")];
        }),
    ];
    let mut messages: BTreeSet<String> = BTreeSet::new();
    for (label, break_it) in cases {
        let mut spawn = repair_spawn(TaskKey(3), ALPHA, ALPHA);
        break_it(&mut spawn);
        let error = refuse(&fold, &spawn_event(spawn));
        assert!(
            messages.insert(error.to_string()),
            "the {label} case reports what another case reports: {error}"
        );
    }

    let mut spawn = repair_spawn(TaskKey(3), ALPHA, ALPHA);
    spawn.entry.display_deps.push(TaskId::from("zeta"));
    assert!(matches!(
        refuse(&fold, &spawn_event(spawn)),
        FoldError::MalformedEntry { key: 3, .. }
    ));
}

#[test]
fn a_spawns_admission_and_its_entrys_admission_are_one_statement() {
    let mut fold = started();
    merge_task(&mut fold, ALPHA, 0, 0);

    let mut human_required = repair_spawn(TaskKey(3), ALPHA, ALPHA);
    human_required.admission = SpawnAdmission::HumanRequired {
        limit: 1,
        question: question("q-admission-Ünicode", TaskKey(3)),
    };
    accepts(&fold, &spawn_event(human_required.clone()));

    let mut wrong_limit = human_required.clone();
    wrong_limit.admission = SpawnAdmission::HumanRequired {
        limit: 5,
        question: question("q-admission-Ünicode", TaskKey(3)),
    };
    assert!(matches!(
        refuse(&fold, &spawn_event(wrong_limit)),
        FoldError::MalformedEntry { key: 3, .. }
    ));

    let mut clipped = repair_spawn(TaskKey(3), ALPHA, ALPHA);
    clip_to_human_binding(&mut clipped, vec!["  Codex-CLI  ".to_owned()]);
    let mut disagreeing = clipped.clone();
    disagreeing.admission = SpawnAdmission::HumanBinding {
        options: vec!["copilot".to_owned()],
        question: question("q-binding-Ünicode", TaskKey(3)),
    };
    assert!(matches!(
        refuse(&fold, &spawn_event(disagreeing)),
        FoldError::MalformedEntry { key: 3, .. }
    ));

    let mut runnable_over_clipped = clipped.clone();
    runnable_over_clipped.admission = SpawnAdmission::Runnable;
    assert!(matches!(
        refuse(&fold, &spawn_event(runnable_over_clipped)),
        FoldError::MalformedEntry { key: 3, .. }
    ));

    let mut binding_over_runnable = repair_spawn(TaskKey(3), ALPHA, ALPHA);
    binding_over_runnable.admission = SpawnAdmission::HumanBinding {
        options: vec!["  Codex-CLI  ".to_owned()],
        question: question("q-binding-Ünicode", TaskKey(3)),
    };
    assert!(matches!(
        refuse(&fold, &spawn_event(binding_over_runnable)),
        FoldError::MalformedEntry { key: 3, .. }
    ));

    let mut unanswerable = clipped;
    unanswerable.admission = SpawnAdmission::HumanBinding {
        options: vec!["  Codex-CLI  ".to_owned()],
        question: FrozenQuestion {
            options: Vec::new(),
            ..question("q-binding-Ünicode", TaskKey(3))
        },
    };
    assert!(matches!(
        refuse(&fold, &spawn_event(unanswerable)),
        FoldError::UnanswerableQuestion { .. }
    ));
}

#[test]
fn a_spawn_parks_exactly_when_its_admission_needs_a_person() {
    let mut fold = started();
    merge_task(&mut fold, ALPHA, 0, 0);
    let mut runnable = fold.clone();
    apply(
        &mut runnable,
        &spawn_event(repair_spawn(TaskKey(3), ALPHA, ALPHA)),
    );
    assert_eq!(runnable.task_state(TaskKey(3)), Some(TaskState::Pending));
    assert!(runnable.open_questions().expect("started").is_empty());

    let mut clipped_fold = fold.clone();
    let mut spawn = repair_spawn(TaskKey(3), ALPHA, ALPHA);
    clip_to_human_binding(&mut spawn, vec!["  Codex-CLI  ".to_owned()]);
    apply(&mut clipped_fold, &spawn_event(spawn));
    assert_eq!(
        clipped_fold.task_state(TaskKey(3)),
        Some(TaskState::AwaitingInput)
    );
    assert_eq!(clipped_fold.open_questions().expect("started").len(), 1);
}

#[test]
fn a_dispatch_opens_one_dense_generation_of_a_pending_task() {
    let base = sha("base");
    let mut fold = started();
    apply(&mut fold, &dispatch(ZETA, 0, &base));

    assert!(matches!(
        refuse(&fold, &dispatch(ZETA, 1, &base)),
        FoldError::NotTheOpenGeneration { key: 0, .. }
    ));
    let start = attempt_started(&fold, ZETA, 0, 1, 0);
    apply(&mut fold, &start);
    apply(
        &mut fold,
        &settle(
            ZETA,
            0,
            1,
            AttemptSettlement::Closed {
                transition: SettlementTransition::Retry,
                lease: LeaseDisposition::PredictedReleased,
            },
        ),
    );
    assert!(matches!(
        refuse(&fold, &dispatch(ZETA, 2, &base)),
        FoldError::NonDenseKey { key: 2, len: 1, .. }
    ));
    accepts(&fold, &dispatch(ZETA, 1, &base));

    let mut merged_fold = started();
    merge_task(&mut merged_fold, ALPHA, 0, 0);
    assert!(matches!(
        refuse(&merged_fold, &dispatch(ALPHA, 1, &base)),
        FoldError::WrongTaskState {
            key: 1,
            state: "merged",
            ..
        }
    ));
    assert!(matches!(
        refuse(&merged_fold, &dispatch(TaskKey(9), 0, &base)),
        FoldError::UnknownKey { key: 9, .. }
    ));
}

struct HintShape {
    id: &'static str,
    hints: &'static [&'static str],
    derives: Option<&'static [&'static str]>,
}

const HINT_SHAPES: &[HintShape] = &[
    HintShape {
        id: "literal",
        hints: &["src/literal"],
        derives: Some(&["src/literal"]),
    },
    HintShape {
        id: "trailing",
        hints: &["src/trailing/"],
        derives: Some(&["src/trailing"]),
    },
    HintShape {
        id: "star",
        hints: &["src/star/*.rs"],
        derives: Some(&["src/star"]),
    },
    HintShape {
        id: "question",
        hints: &["src/question/?.rs"],
        derives: Some(&["src/question"]),
    },
    HintShape {
        id: "bracket",
        hints: &["src/bracket/[ab].rs"],
        derives: Some(&["src/bracket"]),
    },
    HintShape {
        id: "brace",
        hints: &["src/brace/{a,b}.rs"],
        derives: Some(&["src/brace"]),
    },
    HintShape {
        id: "backslash",
        hints: &[r"src\backslash\deep"],
        derives: None,
    },
    HintShape {
        id: "doubled",
        hints: &["src/doubled//inner/"],
        derives: Some(&["src/doubled//inner"]),
    },
    HintShape {
        id: "unicode",
        hints: &["src/Über/"],
        derives: Some(&["src/Über"]),
    },
    HintShape {
        id: "several",
        hints: &["zz/last", "aa/first", "build.rs"],
        derives: Some(&["zz/last", "aa/first", "build.rs"]),
    },
    HintShape {
        id: "leading-glob",
        hints: &["**/anywhere.rs"],
        derives: None,
    },
    HintShape {
        id: "empty-hint",
        hints: &[""],
        derives: None,
    },
    HintShape {
        id: "bare-separator",
        hints: &["/"],
        derives: None,
    },
    HintShape {
        id: "one-narrow-one-wide",
        hints: &["src/narrow", "**/wide.rs"],
        derives: None,
    },
    HintShape {
        id: "no-hints",
        hints: &[],
        derives: None,
    },
];

fn hint_shape_region(shape: &HintShape) -> PathSet {
    match shape.derives {
        None => PathSet::RepoWide,
        Some(prefixes) => PathSet::Prefixes {
            paths: prefixes.iter().copied().map(GitPath::from).collect(),
        },
    }
}

fn hint_shape_plan() -> Plan {
    Plan {
        source: PlanSource {
            adapter: "markdown".to_owned(),
            hash: "frozen-hint-shape-hash".to_owned(),
        },
        tasks: HINT_SHAPES
            .iter()
            .map(|shape| task_of(shape.id, &[], shape.hints, None))
            .collect(),
        artifacts: vec![Artifact {
            id: ArtifactId::from("contract"),
            produced_by: Some(TaskId::from(HINT_SHAPES[0].id)),
        }],
    }
}

fn hint_shape_inputs() -> FrozenInputs {
    FrozenInputs {
        plan: hint_shape_plan(),
        normalized_plan_digest: NORMALIZED_DIGEST.to_owned(),
    }
}

fn hint_shape_started() -> TopologyFold {
    let plan = hint_shape_plan();
    let unauthenticated = RunStarted4 {
        plan_hash: plan.source.hash.clone(),
        chains: plan.tasks.iter().map(|t| chain(t.id.as_str())).collect(),
        reviews: review_plan(plan.tasks.len()),
        registry_digest: String::new(),
        ..run_started_unauthenticated()
    };
    let digest = TaskRegistry::originals_with_agents(
        &plan,
        &unauthenticated.registry_record(),
        &unauthenticated.probed_agents,
    )
    .expect("the hint-shape record derives a registry")
    .digest();
    let event = ev(TopologyEventBody::RunStarted {
        data: Box::new(RunStarted4 {
            registry_digest: digest,
            ..unauthenticated
        }),
    });
    let mut fold = TopologyFold::new(hint_shape_inputs());
    apply(&mut fold, &event);
    fold
}

fn hint_shape_dispatch(key: TaskKey, paths: PathSet) -> TopologyEvent {
    ev(TopologyEventBody::TaskDispatched {
        data: TaskDispatched {
            key,
            generation: GenerationId(0),
            base_sha: sha("base"),
            worktree_path: format!("/private/workspaces/tasks/k{}-g0", key.0),
            lease: LeaseGrant::Predicted { paths },
            source_candidate: None,
        },
    })
}

#[test]
fn every_hint_shape_derives_the_region_the_rule_states_and_the_door_takes_it() {
    let fold = hint_shape_started();
    for (index, shape) in HINT_SHAPES.iter().enumerate() {
        let key = TaskKey(u32::try_from(index).expect("a small fixture registry"));
        let expected = hint_shape_region(shape);
        assert_eq!(
            fold.predicted_region(key),
            Some(expected.clone()),
            "`{}`: the derivation is not the region the rule states",
            shape.id
        );
        accepts(&fold, &hint_shape_dispatch(key, expected));
    }
    assert!(
        HINT_SHAPES.iter().any(|shape| shape.derives.is_none())
            && HINT_SHAPES.iter().any(|shape| shape.derives.is_some()),
        "a table with only one answer could not tell the two classifications apart"
    );
}

#[test]
fn a_dispatch_that_records_a_region_the_hints_do_not_derive_is_refused() {
    let fold = hint_shape_started();
    let key_of = |id: &str| {
        TaskKey(
            u32::try_from(
                HINT_SHAPES
                    .iter()
                    .position(|shape| shape.id == id)
                    .expect("a fixture shape"),
            )
            .expect("a small fixture registry"),
        )
    };
    let narrowed = |paths: &[&str]| PathSet::Prefixes {
        paths: paths.iter().copied().map(GitPath::from).collect(),
    };

    let cases: Vec<(&str, TaskKey, PathSet)> = vec![
        (
            "the hint, unstripped",
            key_of("star"),
            narrowed(&["src/star/*.rs"]),
        ),
        (
            "a component missing",
            key_of("several"),
            narrowed(&["zz/last", "aa/first"]),
        ),
        (
            "a component added",
            key_of("several"),
            narrowed(&["zz/last", "aa/first", "build.rs", "src/extra"]),
        ),
        (
            "the components reordered",
            key_of("several"),
            narrowed(&["aa/first", "build.rs", "zz/last"]),
        ),
        (
            "a separator normalised away",
            key_of("doubled"),
            narrowed(&["src/doubled/inner"]),
        ),
        (
            "the case folded",
            key_of("unicode"),
            narrowed(&["src/über"]),
        ),
        ("widened to repo-wide", key_of("literal"), PathSet::RepoWide),
        (
            "narrowed from repo-wide",
            key_of("leading-glob"),
            narrowed(&["src/anywhere"]),
        ),
        ("emptied", key_of("literal"), narrowed(&[])),
    ];

    for (label, key, recorded) in cases {
        let derived = fold
            .predicted_region(key)
            .expect("the fixture run has started");
        assert_ne!(
            recorded, derived,
            "{label}: the perturbation is not a perturbation"
        );
        let error = refuse(&fold, &hint_shape_dispatch(key, recorded));
        let FoldError::MalformedEntry {
            key: named, detail, ..
        } = &error
        else {
            panic!("{label}: refused as {error} rather than as a malformed entry");
        };
        assert_eq!(*named, key.0, "{label}: the refusal names another task");
        assert!(
            detail.contains("this entry's path hints derive"),
            "{label}: the refusal does not say what it derived: {detail}"
        );
    }
}

#[test]
fn the_dispatch_fixture_records_the_region_the_fold_derives() {
    let fold = started();
    for key in [ZETA, ALPHA, MID] {
        let event = dispatch(key, 0, &sha("base"));
        let TopologyEventBody::TaskDispatched { data } = &event.body else {
            panic!("the dispatch fixture builds a task_dispatched");
        };
        let LeaseGrant::Predicted { paths } = &data.lease else {
            panic!("an ordinary dispatch takes a predicted lease");
        };
        assert_eq!(
            Some(paths.clone()),
            fold.predicted_region(key),
            "the fixture region for task {} is not the one the fold derives",
            key.0
        );
    }
}

#[test]
fn a_dispatch_takes_the_holding_its_origin_implies() {
    let base = sha("base");
    let mut fold = started();
    merge_task(&mut fold, ALPHA, 0, 0);
    apply(
        &mut fold,
        &spawn_event(repair_spawn(TaskKey(3), ALPHA, ALPHA)),
    );

    let repair_dispatch = |lease: LeaseGrant, source: Option<CandidateRef>| {
        ev(TopologyEventBody::TaskDispatched {
            data: TaskDispatched {
                key: TaskKey(3),
                generation: GenerationId(0),
                base_sha: base.clone(),
                worktree_path: "/private/workspaces/tasks/k3-g0".to_owned(),
                lease,
                source_candidate: source,
            },
        })
    };
    accepts(
        &fold,
        &repair_dispatch(
            LeaseGrant::InheritedLineage { root: ALPHA },
            Some(candidate_of(ALPHA, 0)),
        ),
    );
    assert!(matches!(
        refuse(
            &fold,
            &repair_dispatch(
                LeaseGrant::Predicted {
                    paths: region(TaskKey(3))
                },
                Some(candidate_of(ALPHA, 0))
            )
        ),
        FoldError::MalformedEntry { key: 3, .. }
    ));
    assert!(matches!(
        refuse(
            &fold,
            &repair_dispatch(
                LeaseGrant::InheritedLineage { root: ZETA },
                Some(candidate_of(ALPHA, 0))
            )
        ),
        FoldError::MalformedEntry { key: 3, .. }
    ));
    assert!(matches!(
        refuse(
            &fold,
            &repair_dispatch(LeaseGrant::InheritedLineage { root: ALPHA }, None)
        ),
        FoldError::MalformedEntry { key: 3, .. }
    ));

    let ordinary = ev(TopologyEventBody::TaskDispatched {
        data: TaskDispatched {
            key: ZETA,
            generation: GenerationId(0),
            base_sha: base.clone(),
            worktree_path: "/private/workspaces/tasks/k0-g0".to_owned(),
            lease: LeaseGrant::InheritedLineage { root: ALPHA },
            source_candidate: None,
        },
    });
    assert!(matches!(
        refuse(&fold, &ordinary),
        FoldError::MalformedEntry { key: 0, .. }
    ));
    let materializing = ev(TopologyEventBody::TaskDispatched {
        data: TaskDispatched {
            key: ZETA,
            generation: GenerationId(0),
            base_sha: base,
            worktree_path: "/private/workspaces/tasks/k0-g0".to_owned(),
            lease: LeaseGrant::Predicted {
                paths: region(ZETA),
            },
            source_candidate: Some(candidate_of(ALPHA, 0)),
        },
    });
    assert!(matches!(
        refuse(&fold, &materializing),
        FoldError::MalformedEntry { key: 0, .. }
    ));
}
