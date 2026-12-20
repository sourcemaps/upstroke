use super::*;

pub(super) fn run_an_override_is_the_binding_the_frozen_admission_authorized_and_no_other() {
    let mut fold = started();
    merge_task(&mut fold, ALPHA, 0, 0);
    let mut spawn = repair_spawn(TaskKey(3), ALPHA, ALPHA);
    let options = vec!["  Codex-CLI  ".to_owned(), "copilot".to_owned()];
    clip_to_human_binding(&mut spawn, options.clone());
    apply(&mut fold, &spawn_event(spawn));

    let override_for = |option_index: u32, agent: &str| BindingOverride {
        key: TaskKey(3),
        question: QuestionId::from("q-binding-Ünicode"),
        option_index,
        agent: agent.to_owned(),
        model: "gpt-5.6".to_owned(),
        effort: Effort::XHigh,
    };
    let answer = |option_index: u32, binding: Option<BindingOverride>| {
        answered(
            TaskKey(3),
            "q-binding-Ünicode",
            Answer4::Answered {
                option_index,
                binding_override: binding,
            },
        )
    };

    for (index, agent) in options.iter().enumerate() {
        let index = u32::try_from(index).expect("two options");
        accepts(&fold, &answer(index, Some(override_for(index, agent))));
    }

    for (label, index, agent) in [
        ("the other option's agent", 0_u32, "copilot"),
        ("the other option's agent", 1, "  Codex-CLI  "),
        ("an unauthorized agent", 0, "claude-code"),
        ("an unauthorized agent", 1, "ÜBER-agent-Ωmega"),
    ] {
        assert!(
            matches!(
                refuse(&fold, &answer(index, Some(override_for(index, agent)))),
                FoldError::WrongQuestion { .. }
            ),
            "{label}: option {index} authorized `{}` and `{agent}` was installed anyway",
            options[index as usize]
        );
    }

    assert!(matches!(
        refuse(&fold, &answer(0, None)),
        FoldError::WrongQuestion { .. }
    ));

    apply(&mut fold, &raised("q-park-Ünicode", ZETA));
    let smuggled = answered(
        ZETA,
        "q-park-Ünicode",
        Answer4::Answered {
            option_index: 1,
            binding_override: Some(BindingOverride {
                key: ZETA,
                question: QuestionId::from("q-park-Ünicode"),
                option_index: 1,
                agent: "ÜBER-agent-Ωmega".to_owned(),
                model: "a-model-nobody-froze".to_owned(),
                effort: Effort::XHigh,
            }),
        },
    );
    assert!(
        matches!(refuse(&fold, &smuggled), FoldError::WrongQuestion { .. }),
        "an ordinary park installed a binding its admission never authorized"
    );
    accepts(
        &fold,
        &answered(
            ZETA,
            "q-park-Ünicode",
            Answer4::Answered {
                option_index: 1,
                binding_override: None,
            },
        ),
    );
    assert_eq!(
        fold.binding_override(ZETA),
        None,
        "no refused override was installed"
    );

    let mut required = repair_spawn(TaskKey(4), ALPHA, ALPHA);
    required.entry.display_id = TaskId::from(
        crate::topology::registry::repair_display_id(1, &TaskId::from("alpha")).as_str(),
    );
    required.admission = SpawnAdmission::HumanRequired {
        limit: 1,
        question: question("q-required-Ünicode", TaskKey(4)),
    };
    apply(&mut fold, &spawn_event(required));
    assert!(matches!(
        refuse(
            &fold,
            &answered(
                TaskKey(4),
                "q-required-Ünicode",
                Answer4::Answered {
                    option_index: 0,
                    binding_override: Some(BindingOverride {
                        key: TaskKey(4),
                        question: QuestionId::from("q-required-Ünicode"),
                        option_index: 0,
                        agent: "  Codex-CLI  ".to_owned(),
                        model: "gpt-5.6".to_owned(),
                        effort: Effort::XHigh,
                    }),
                },
            )
        ),
        FoldError::WrongQuestion { .. }
    ));
}

pub(super) fn run_an_answer_may_not_take_an_option_its_admission_authorized_no_binding_for() {
    let mut fold = started();
    merge_task(&mut fold, ALPHA, 0, 0);
    let mut spawn = repair_spawn(BETA, ALPHA, ALPHA);
    let options = vec!["  Codex-CLI  ".to_owned(), "copilot".to_owned()];
    clip_to_human_binding(&mut spawn, options.clone());
    apply(&mut fold, &spawn_event(spawn));

    let offered = question("q-binding-Ünicode", BETA).options.len();
    assert_eq!(
        (offered, options.len()),
        (3, 2),
        "the fixture under test offers more options than it authorizes bindings for"
    );

    let beyond = |binding_override| {
        answered(
            BETA,
            "q-binding-Ünicode",
            Answer4::Answered {
                option_index: 2,
                binding_override,
            },
        )
    };

    let FoldError::WrongQuestion { detail, .. } = refuse(&fold, &beyond(None)) else {
        panic!("an option the question offers is not refused for being out of range");
    };
    assert_eq!(
        detail,
        "asked for a binding and this answer names none, so its task has no binding to run"
    );

    let override_at_two = BindingOverride {
        key: BETA,
        question: QuestionId::from("q-binding-Ünicode"),
        option_index: 2,
        agent: "claude-code".to_owned(),
        model: "gpt-5.6".to_owned(),
        effort: Effort::XHigh,
    };
    let FoldError::WrongQuestion { detail, .. } = refuse(&fold, &beyond(Some(override_at_two)))
    else {
        panic!("an override at an option no binding was authorized for is refused as one");
    };
    assert_eq!(detail, "authorized 2 binding(s) and this chose 2");
}

pub(super) fn run_an_override_replaces_the_frozen_binding_for_every_later_attempt() {
    let base = sha("base");
    let mut fold = started();
    let mut spawn = repair_spawn(TaskKey(3), ALPHA, ALPHA);
    merge_task(&mut fold, ALPHA, 0, 0);
    clip_to_human_binding(
        &mut spawn,
        vec!["  Codex-CLI  ".to_owned(), "copilot".to_owned()],
    );
    apply(&mut fold, &spawn_event(spawn));

    let override_binding = BindingOverride {
        key: TaskKey(3),
        question: QuestionId::from("q-binding-Ünicode"),
        option_index: 1,
        agent: "copilot".to_owned(),
        model: "gpt-5.6".to_owned(),
        effort: Effort::XHigh,
    };
    apply(
        &mut fold,
        &answered(
            TaskKey(3),
            "q-binding-Ünicode",
            Answer4::Answered {
                option_index: 1,
                binding_override: Some(override_binding.clone()),
            },
        ),
    );
    assert_eq!(
        fold.binding_override(TaskKey(3)),
        Some(&override_binding),
        "an accepted override is what later attempts are checked against"
    );
    assert_eq!(fold.task_state(TaskKey(3)), Some(TaskState::Pending));

    apply(
        &mut fold,
        &ev(TopologyEventBody::TaskDispatched {
            data: TaskDispatched {
                key: TaskKey(3),
                generation: GenerationId(0),
                base_sha: base,
                worktree_path: "/private/workspaces/tasks/k3-g0".to_owned(),
                lease: LeaseGrant::InheritedLineage { root: ALPHA },
                source_candidate: Some(candidate_of(ALPHA, 0)),
            },
        }),
    );
    let attempt = |binding: RungBinding| {
        ev(TopologyEventBody::AttemptStarted {
            data: AttemptStarted4 {
                key: TaskKey(3),
                generation: GenerationId(0),
                attempt: AttemptNumber(1),
                rung: 0,
                binding,
                pool: None,
                resume_session: None,
                materialization_observed: Some(Materialization::Conflict),
            },
        })
    };
    let authorized = RungBinding::from_override(&override_binding, Tier::Mid);
    assert_eq!(
        authorized,
        RungBinding {
            tier: Tier::Mid,
            agent: "copilot".to_owned(),
            model: "gpt-5.6".to_owned(),
            pinned: true,
            effort: Effort::XHigh,
        },
        "errata E2: the repair ladder's frozen floor is the tier and a human-named binding is a pin"
    );
    assert_eq!(
        fold.rung_binding(TaskKey(3), 0),
        Some(authorized.clone()),
        "the reader the loop dispatches from answers the binding the door accepts"
    );
    assert_eq!(
        fold.frozen_rung_binding(TaskKey(3), 0),
        None,
        "and the frozen half alone has nothing to say about an empty ladder"
    );
    accepts(&fold, &attempt(authorized.clone()));

    type MoveBinding = fn(&mut RungBinding);
    let moves: [(&str, MoveBinding); 6] = [
        ("agent", |b| b.agent = "  Codex-CLI  ".to_owned()),
        ("model", |b| b.model = "claude-opus-5".to_owned()),
        ("effort", |b| b.effort = Effort::Low),
        ("tier below the floor", |b| b.tier = Tier::Small),
        ("tier above the floor", |b| b.tier = Tier::Frontier),
        ("pin", |b| b.pinned = false),
    ];
    for (label, move_field) in moves {
        let mut moved = authorized.clone();
        move_field(&mut moved);
        assert!(
            matches!(
                refuse(&fold, &attempt(moved)),
                FoldError::BindingMismatch { key: 3, .. }
            ),
            "the {label} case ran something the human's answer did not authorize"
        );
    }

    let mut floorless_fold = started();
    merge_task(&mut floorless_fold, ALPHA, 0, 0);
    let mut floorless = repair_spawn(TaskKey(3), ALPHA, ALPHA);
    floorless.entry.ladder.rungs.clear();
    floorless.entry.ladder.tiers.clear();
    floorless.entry.ladder.floor = None;
    floorless.entry.ladder.ceiling = None;
    floorless.entry.ladder.admission = Admission::HumanBinding {
        options: vec!["copilot".to_owned()],
    };
    floorless.admission = SpawnAdmission::HumanBinding {
        options: vec!["copilot".to_owned()],
        question: question("q-floorless-Ünicode", TaskKey(3)),
    };
    apply(&mut floorless_fold, &spawn_event(floorless));
    apply(
        &mut floorless_fold,
        &answered(
            TaskKey(3),
            "q-floorless-Ünicode",
            Answer4::Answered {
                option_index: 0,
                binding_override: Some(BindingOverride {
                    key: TaskKey(3),
                    question: QuestionId::from("q-floorless-Ünicode"),
                    option_index: 0,
                    agent: "copilot".to_owned(),
                    model: "gpt-5.6".to_owned(),
                    effort: Effort::XHigh,
                }),
            },
        ),
    );
    assert_eq!(
        floorless_fold.rung_binding(TaskKey(3), 0),
        None,
        "an override on a ladder with no floor names no tier to run at"
    );
    apply(
        &mut floorless_fold,
        &ev(TopologyEventBody::TaskDispatched {
            data: TaskDispatched {
                key: TaskKey(3),
                generation: GenerationId(0),
                base_sha: sha("base"),
                worktree_path: "/private/workspaces/tasks/k3-g0".to_owned(),
                lease: LeaseGrant::InheritedLineage { root: ALPHA },
                source_candidate: Some(candidate_of(ALPHA, 0)),
            },
        }),
    );
    let FoldError::BindingMismatch { key: 3, detail, .. } = refuse(
        &floorless_fold,
        &attempt(RungBinding::from_override(&override_binding, Tier::Mid)),
    ) else {
        panic!("an attempt under a floorless override is refused as a binding mismatch");
    };
    assert!(
        detail.contains("records no floor"),
        "the refusal says why no binding can match: {detail}"
    );
}
