use super::*;

#[test]
fn an_attempt_starts_in_the_open_generation_at_the_next_number() {
    let base = sha("base");
    let mut fold = started();
    apply(&mut fold, &dispatch(ZETA, 0, &base));

    let elsewhere = attempt_started(&fold, ZETA, 1, 1, 0);
    assert!(matches!(
        refuse(&fold, &elsewhere),
        FoldError::NotTheOpenGeneration {
            key: 0,
            generation: 1,
            ..
        }
    ));
    let unopened = attempt_started(&fold, ALPHA, 0, 1, 0);
    assert!(matches!(
        refuse(&fold, &unopened),
        FoldError::NotTheOpenGeneration { key: 1, .. }
    ));

    for attempt in [0, 2, 7] {
        let event = attempt_started(&fold, ZETA, 0, attempt, 0);
        assert_eq!(
            refuse(&fold, &event),
            FoldError::WrongAttempt {
                kind: "attempt_started",
                key: 0,
                generation: 0,
                attempt,
                expected: "1".to_owned(),
            }
        );
    }
    let first = attempt_started(&fold, ZETA, 0, 1, 0);
    apply(&mut fold, &first);

    assert!(matches!(
        refuse(&fold, &attempt_started(&fold, ZETA, 0, 2, 0)),
        FoldError::NotTheOpenGeneration { .. }
    ));
    apply(
        &mut fold,
        &settle(
            ZETA,
            0,
            1,
            AttemptSettlement::Retained {
                retained_session: SessionId("sess-ÜNI-0042".to_owned()),
                retained_incarnation: Epoch(0),
            },
        ),
    );
    let resumed = |attempt: u32, session: &str, generation: u32| {
        ev(TopologyEventBody::AttemptStarted {
            data: AttemptStarted4 {
                key: ZETA,
                generation: GenerationId(generation),
                attempt: AttemptNumber(attempt),
                rung: 0,
                binding: frozen_binding(&fold, ZETA, 0),
                pool: Some("codex-plus".to_owned()),
                resume_session: Some(SessionId(session.to_owned())),
                materialization_observed: None,
            },
        })
    };
    assert_eq!(
        refuse(&fold, &resumed(3, "sess-ÜNI-0042", 0)),
        FoldError::WrongAttempt {
            kind: "attempt_started",
            key: 0,
            generation: 0,
            attempt: 3,
            expected: "2".to_owned(),
        }
    );
    accepts(&fold, &resumed(2, "sess-ÜNI-0042", 0));
}

#[test]
fn a_retained_session_belongs_to_the_incarnation_that_retained_it() {
    let base = sha("base");
    let mut fold = started();
    apply(&mut fold, &dispatch(ZETA, 0, &base));
    let start = attempt_started(&fold, ZETA, 0, 1, 0);
    apply(&mut fold, &start);

    assert!(matches!(
        refuse(
            &fold,
            &settle(
                ZETA,
                0,
                1,
                AttemptSettlement::Retained {
                    retained_session: SessionId("sess-ÜNI-0042".to_owned()),
                    retained_incarnation: Epoch(4),
                }
            )
        ),
        FoldError::StaleIncarnation { key: 0, .. }
    ));
    apply(
        &mut fold,
        &settle(
            ZETA,
            0,
            1,
            AttemptSettlement::Retained {
                retained_session: SessionId("sess-ÜNI-0042".to_owned()),
                retained_incarnation: Epoch(0),
            },
        ),
    );

    let resume_with = |fold: &TopologyFold, session: &str| {
        ev(TopologyEventBody::AttemptStarted {
            data: AttemptStarted4 {
                key: ZETA,
                generation: GenerationId(0),
                attempt: AttemptNumber(2),
                rung: 0,
                binding: frozen_binding(fold, ZETA, 0),
                pool: Some("codex-plus".to_owned()),
                resume_session: Some(SessionId(session.to_owned())),
                materialization_observed: None,
            },
        })
    };
    assert!(matches!(
        refuse(&fold, &resume_with(&fold, "sess-other")),
        FoldError::StaleIncarnation { key: 0, .. }
    ));
    accepts(&fold, &resume_with(&fold, "sess-ÜNI-0042"));

    let mut next_epoch = fold.clone();
    apply(&mut next_epoch, &resume(container_runner()));
    assert_eq!(next_epoch.epoch(), Some(Epoch(1)));
    let error = refuse(&next_epoch, &resume_with(&next_epoch, "sess-ÜNI-0042"));
    let FoldError::StaleIncarnation { detail, .. } = error else {
        panic!("a stale incarnation must be refused as one");
    };
    assert!(
        detail.contains("incarnation 0") && detail.contains("1 time(s)"),
        "the refusal has to say which incarnation retained it: {detail}"
    );

    assert!(matches!(
        refuse(&fold, &attempt_started(&fold, ZETA, 0, 2, 0)),
        FoldError::NotTheOpenGeneration { .. }
    ));
    let mut fresh = started();
    apply(&mut fresh, &dispatch(ALPHA, 0, &base));
    let mistaken = ev(TopologyEventBody::AttemptStarted {
        data: AttemptStarted4 {
            key: ALPHA,
            generation: GenerationId(0),
            attempt: AttemptNumber(1),
            rung: 0,
            binding: frozen_binding(&fresh, ALPHA, 0),
            pool: None,
            resume_session: Some(SessionId("sess-invented".to_owned())),
            materialization_observed: None,
        },
    });
    assert!(matches!(
        refuse(&fresh, &mistaken),
        FoldError::NotTheOpenGeneration { key: 1, .. }
    ));
}

#[test]
fn an_attempt_runs_the_frozen_binding_or_the_validated_override() {
    let base = sha("base");
    let mut fold = started();
    apply(&mut fold, &dispatch(ZETA, 0, &base));
    let exact = attempt_started(&fold, ZETA, 0, 1, 0);
    accepts(&fold, &exact);

    let cases: [(&str, BreakBinding); 5] = [
        ("agent", |binding| binding.agent = "copilot".to_owned()),
        ("model", |binding| {
            binding.model = "another-model".to_owned()
        }),
        ("tier", |binding| binding.tier = Tier::Frontier),
        ("effort", |binding| binding.effort = Effort::Medium),
        ("pinned", |binding| binding.pinned = !binding.pinned),
    ];
    for (label, break_it) in cases {
        let mut binding = frozen_binding(&fold, ZETA, 0);
        break_it(&mut binding);
        let event = ev(TopologyEventBody::AttemptStarted {
            data: AttemptStarted4 {
                key: ZETA,
                generation: GenerationId(0),
                attempt: AttemptNumber(1),
                rung: 0,
                binding,
                pool: Some("codex-plus".to_owned()),
                resume_session: None,
                materialization_observed: None,
            },
        });
        assert!(
            matches!(
                refuse(&fold, &event),
                FoldError::BindingMismatch { key: 0, .. }
            ),
            "the {label} case ran a binding the run never froze and was folded anyway"
        );
    }

    let mut off_the_end = attempt_started(&fold, ZETA, 0, 1, 0);
    if let TopologyEventBody::AttemptStarted { data } = &mut off_the_end.body {
        data.rung = 9;
    }
    assert!(matches!(
        refuse(&fold, &off_the_end),
        FoldError::WrongRung { rung: 9, .. }
    ));

    let mut materializing = attempt_started(&fold, ZETA, 0, 1, 0);
    if let TopologyEventBody::AttemptStarted { data } = &mut materializing.body {
        data.materialization_observed = Some(Materialization::Clean);
    }
    assert!(matches!(
        refuse(&fold, &materializing),
        FoldError::MalformedEntry { key: 0, .. }
    ));

    let rungs = u32::try_from(
        fold.registry()
            .expect("started")
            .get(ZETA)
            .expect("zeta")
            .ladder
            .rungs
            .len(),
    )
    .expect("a small fixture ladder");
    assert_eq!(rungs, 3, "zeta's fixture ladder has three rungs to walk");
    for rung in 0..rungs {
        let generation = rung;
        accepts(&fold, &attempt_started(&fold, ZETA, generation, 1, rung));
        let entry = fold.registry().expect("started").get(ZETA).expect("zeta");
        let tier = entry
            .ladder
            .rungs
            .get(rung as usize)
            .expect("the walk stays on the ladder")
            .tier;
        let mut wrong_effort = frozen_binding(&fold, ZETA, rung as usize);
        wrong_effort.effort = entry.ladder.effort.review;
        assert_ne!(
            wrong_effort.effort,
            entry.ladder.effort.implementation_for(tier),
            "the fixture's review effort must differ from every rung's, or this proves nothing"
        );
        let event = ev(TopologyEventBody::AttemptStarted {
            data: AttemptStarted4 {
                key: ZETA,
                generation: GenerationId(generation),
                attempt: AttemptNumber(1),
                rung,
                binding: wrong_effort,
                pool: None,
                resume_session: None,
                materialization_observed: None,
            },
        });
        assert!(matches!(
            refuse(&fold, &event),
            FoldError::BindingMismatch { .. }
        ));
        if rung + 1 < rungs {
            let climb = attempt_started(&fold, ZETA, generation, 1, rung);
            apply(&mut fold, &climb);
            apply(
                &mut fold,
                &settle(
                    ZETA,
                    generation,
                    1,
                    AttemptSettlement::Closed {
                        transition: SettlementTransition::Escalated { rung: rung + 1 },
                        lease: LeaseDisposition::PredictedReleased,
                    },
                ),
            );
            apply(&mut fold, &dispatch(ZETA, generation + 1, &base));
        }
    }
}

#[test]
fn an_override_is_the_binding_the_frozen_admission_authorized_and_no_other() {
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

#[test]
fn an_answer_may_not_take_an_option_its_admission_authorized_no_binding_for() {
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

#[test]
fn an_interruption_closes_its_generation_and_returns_its_task_to_pending() {
    let base = sha("base");
    let mut fold = started();
    apply(&mut fold, &dispatch(ZETA, 0, &base));
    let start = attempt_started(&fold, ZETA, 0, 1, 0);
    apply(&mut fold, &start);
    assert!(
        fold.leases()
            .expect("started")
            .holds(LeaseOwner::Generation {
                key: ZETA,
                generation: GenerationId(0),
            })
    );

    let interrupt = |lease| {
        ev(TopologyEventBody::AttemptInterrupted {
            data: AttemptInterrupted4 {
                key: ZETA,
                generation: GenerationId(0),
                attempt: AttemptNumber(1),
                lease,
                detail: "  the coordinator died  ".to_owned(),
            },
        })
    };
    assert!(matches!(
        refuse(&fold, &interrupt(LeaseDisposition::PredictedRetained)),
        FoldError::InvalidLeaseDisposition { .. }
    ));
    assert!(matches!(
        refuse(&fold, &interrupt(LeaseDisposition::LineageHeld)),
        FoldError::InvalidLeaseDisposition { .. }
    ));
    apply(&mut fold, &interrupt(LeaseDisposition::PredictedReleased));

    assert_eq!(fold.task_state(ZETA), Some(TaskState::Pending));
    assert!(
        !fold
            .leases()
            .expect("started")
            .holds(LeaseOwner::Generation {
                key: ZETA,
                generation: GenerationId(0),
            }),
        "the ordinary lease survived a generation that closed"
    );
    let task = fold.task(ZETA).expect("zeta");
    assert!(
        task.open().is_none(),
        "the interrupted generation is still open"
    );
    assert_eq!(task.generations.len(), 1);

    assert!(matches!(
        refuse(
            &fold,
            &ev(TopologyEventBody::GenerationClosed {
                data: GenerationClosed {
                    key: ZETA,
                    generation: GenerationId(0),
                    reason: GenerationCloseReason::WorktreeMissing,
                    lease: LeaseDisposition::PredictedReleased,
                },
            })
        ),
        FoldError::NotTheOpenGeneration { .. }
    ));
    assert!(matches!(
        refuse(&fold, &attempt_started(&fold, ZETA, 0, 2, 0)),
        FoldError::NotTheOpenGeneration { .. }
    ));
    assert!(matches!(
        refuse(&fold, &dispatch(ZETA, 0, &base)),
        FoldError::NonDenseKey { .. }
    ));
    accepts(&fold, &dispatch(ZETA, 1, &base));

    apply(&mut fold, &dispatch(ZETA, 1, &base));
    let close = |generation: u32| {
        ev(TopologyEventBody::GenerationClosed {
            data: GenerationClosed {
                key: ZETA,
                generation: GenerationId(generation),
                reason: GenerationCloseReason::WorktreeMissing,
                lease: LeaseDisposition::PredictedReleased,
            },
        })
    };
    for stale in [0_u32, 2, 9] {
        assert!(
            matches!(
                refuse(&fold, &close(stale)),
                FoldError::NotTheOpenGeneration { .. }
            ),
            "a close naming generation {stale} was applied while 1 was the open one"
        );
    }
    accepts(&fold, &close(1));

    let mut lineage = started();
    merge_task(&mut lineage, ALPHA, 0, 0);
    apply(
        &mut lineage,
        &spawn_event(repair_spawn(TaskKey(3), ALPHA, ALPHA)),
    );
    apply(
        &mut lineage,
        &ev(TopologyEventBody::TaskDispatched {
            data: TaskDispatched {
                key: TaskKey(3),
                generation: GenerationId(0),
                base_sha: base.clone(),
                worktree_path: "/private/workspaces/tasks/k3-g0".to_owned(),
                lease: LeaseGrant::InheritedLineage { root: ALPHA },
                source_candidate: Some(candidate_of(ALPHA, 0)),
            },
        }),
    );
    let repair_start = ev(TopologyEventBody::AttemptStarted {
        data: AttemptStarted4 {
            key: TaskKey(3),
            generation: GenerationId(0),
            attempt: AttemptNumber(1),
            rung: 0,
            binding: frozen_binding(&lineage, TaskKey(3), 0),
            pool: None,
            resume_session: None,
            materialization_observed: Some(Materialization::Clean),
        },
    });
    apply(&mut lineage, &repair_start);
    let held = lineage.leases().cloned();
    apply(
        &mut lineage,
        &ev(TopologyEventBody::AttemptInterrupted {
            data: AttemptInterrupted4 {
                key: TaskKey(3),
                generation: GenerationId(0),
                attempt: AttemptNumber(1),
                lease: LeaseDisposition::LineageHeld,
                detail: "  the coordinator died  ".to_owned(),
            },
        }),
    );
    assert_eq!(lineage.task_state(TaskKey(3)), Some(TaskState::Pending));
    assert!(lineage.task(TaskKey(3)).expect("repair").open().is_none());
    assert_eq!(
        lineage.leases().cloned(),
        held,
        "an interrupted repair changed a holding, and a lineage member holds none of its own"
    );
}

#[test]
fn an_override_replaces_the_frozen_binding_for_every_later_attempt() {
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

#[test]
fn a_settlement_records_the_disposition_its_holding_admits() {
    let base = sha("base");
    let mut ordinary = started();
    apply(&mut ordinary, &dispatch(ZETA, 0, &base));
    let start = attempt_started(&ordinary, ZETA, 0, 1, 0);
    apply(&mut ordinary, &start);

    let mut lineage = started();
    merge_task(&mut lineage, ALPHA, 0, 0);
    apply(
        &mut lineage,
        &spawn_event(repair_spawn(TaskKey(3), ALPHA, ALPHA)),
    );
    apply(
        &mut lineage,
        &ev(TopologyEventBody::TaskDispatched {
            data: TaskDispatched {
                key: TaskKey(3),
                generation: GenerationId(0),
                base_sha: base.clone(),
                worktree_path: "/private/workspaces/tasks/k3-g0".to_owned(),
                lease: LeaseGrant::InheritedLineage { root: ALPHA },
                source_candidate: Some(candidate_of(ALPHA, 0)),
            },
        }),
    );
    let repair_start = ev(TopologyEventBody::AttemptStarted {
        data: AttemptStarted4 {
            key: TaskKey(3),
            generation: GenerationId(0),
            attempt: AttemptNumber(1),
            rung: 0,
            binding: frozen_binding(&lineage, TaskKey(3), 0),
            pool: None,
            resume_session: None,
            materialization_observed: Some(Materialization::Clean),
        },
    });
    apply(&mut lineage, &repair_start);

    let dispositions = [
        LeaseDisposition::PredictedReleased,
        LeaseDisposition::PredictedRetained,
        LeaseDisposition::LineageHeld,
    ];
    for (holding, fold, key) in [
        ("ordinary", &ordinary, ZETA),
        ("lineage", &lineage, TaskKey(3)),
    ] {
        for disposition in dispositions {
            let closing = settle(
                key,
                0,
                1,
                AttemptSettlement::Closed {
                    transition: SettlementTransition::Failed {
                        halts_run: false,
                        reason: "  the ladder ran out  ".to_owned(),
                    },
                    lease: disposition,
                },
            );
            let closing_ok = disposition
                == if holding == "ordinary" {
                    LeaseDisposition::PredictedReleased
                } else {
                    LeaseDisposition::LineageHeld
                };
            assert_eq!(
                fold.plan_transition(&closing).is_ok(),
                closing_ok,
                "a {holding} generation that closes and records {disposition:?}"
            );

            let interrupted = ev(TopologyEventBody::AttemptInterrupted {
                data: AttemptInterrupted4 {
                    key,
                    generation: GenerationId(0),
                    attempt: AttemptNumber(1),
                    lease: disposition,
                    detail: "  the coordinator died  ".to_owned(),
                },
            });
            assert_eq!(
                fold.plan_transition(&interrupted).is_ok(),
                closing_ok,
                "a {holding} generation that is interrupted and records {disposition:?}"
            );

            for recorded in [
                LeaseDisposition::PredictedRetained,
                LeaseDisposition::PredictedReleased,
                LeaseDisposition::LineageHeld,
            ] {
                let succeeded = settle(
                    key,
                    0,
                    1,
                    AttemptSettlement::Closed {
                        transition: SettlementTransition::Succeeded,
                        lease: recorded,
                    },
                );
                assert!(
                    fold.plan_transition(&succeeded).is_err(),
                    "a {holding} generation accepted a `succeeded` settlement recording \
                         {recorded:?}; `candidate_prepared` is the sole successful settlement"
                );
            }
        }
    }
}

#[test]
fn a_settlement_applies_only_to_the_attempt_that_is_running() {
    let base = sha("base");
    let mut fold = started();
    apply(&mut fold, &dispatch(ZETA, 0, &base));
    let closed = || AttemptSettlement::Closed {
        transition: SettlementTransition::Retry,
        lease: LeaseDisposition::PredictedReleased,
    };
    assert!(matches!(
        refuse(&fold, &settle(ZETA, 0, 1, closed())),
        FoldError::NotTheOpenGeneration { key: 0, .. }
    ));
    let start = attempt_started(&fold, ZETA, 0, 1, 0);
    apply(&mut fold, &start);
    accepts(&fold, &settle(ZETA, 0, 1, closed()));
    assert!(matches!(
        refuse(&fold, &settle(ALPHA, 0, 1, closed())),
        FoldError::NotTheOpenGeneration { key: 1, .. }
    ));
    assert!(matches!(
        refuse(&fold, &settle(ZETA, 1, 1, closed())),
        FoldError::NotTheOpenGeneration {
            key: 0,
            generation: 1,
            ..
        }
    ));
    assert_eq!(
        refuse(&fold, &settle(ZETA, 0, 2, closed())),
        FoldError::WrongAttempt {
            kind: "attempt_finished",
            key: 0,
            generation: 0,
            attempt: 2,
            expected: "1".to_owned(),
        }
    );
    let interrupt = |key: TaskKey, generation: u32, attempt: u32| {
        ev(TopologyEventBody::AttemptInterrupted {
            data: AttemptInterrupted4 {
                key,
                generation: GenerationId(generation),
                attempt: AttemptNumber(attempt),
                lease: LeaseDisposition::PredictedReleased,
                detail: "  the coordinator died  ".to_owned(),
            },
        })
    };
    accepts(&fold, &interrupt(ZETA, 0, 1));
    assert!(fold.plan_transition(&interrupt(ALPHA, 0, 1)).is_err());
    assert!(fold.plan_transition(&interrupt(ZETA, 1, 1)).is_err());
    assert!(fold.plan_transition(&interrupt(ZETA, 0, 2)).is_err());
}

#[test]
fn a_generation_is_closed_only_from_an_open_class_with_no_attempt() {
    let base = sha("base");
    let closed_event = |key: TaskKey, generation: u32, lease: LeaseDisposition| {
        ev(TopologyEventBody::GenerationClosed {
            data: GenerationClosed {
                key,
                generation: GenerationId(generation),
                reason: GenerationCloseReason::RunEnding {
                    outcome: RunOutcome::Parked,
                },
                lease,
            },
        })
    };

    let mut fold = started();
    apply(&mut fold, &dispatch(ZETA, 0, &base));
    accepts(
        &fold,
        &closed_event(ZETA, 0, LeaseDisposition::PredictedReleased),
    );

    let start = attempt_started(&fold, ZETA, 0, 1, 0);
    apply(&mut fold, &start);
    assert!(matches!(
        refuse(
            &fold,
            &closed_event(ZETA, 0, LeaseDisposition::PredictedReleased)
        ),
        FoldError::NotTheOpenGeneration { key: 0, .. }
    ));

    let mut retained = fold.clone();
    apply(
        &mut retained,
        &settle(
            ZETA,
            0,
            1,
            AttemptSettlement::Retained {
                retained_session: SessionId("sess-ÜNI-0042".to_owned()),
                retained_incarnation: Epoch(0),
            },
        ),
    );
    accepts(
        &retained,
        &closed_event(ZETA, 0, LeaseDisposition::PredictedReleased),
    );

    let mut promoting = fold.clone();
    apply(&mut promoting, &candidate_prepared(ZETA, 0, &base));
    assert!(matches!(
        refuse(
            &promoting,
            &closed_event(ZETA, 0, LeaseDisposition::PredictedReleased)
        ),
        FoldError::NotTheOpenGeneration { key: 0, .. }
    ));

    let mut over = promoting.clone();
    apply(&mut over, &candidate_created(ZETA, 0));
    assert!(matches!(
        refuse(
            &over,
            &closed_event(ZETA, 0, LeaseDisposition::PredictedReleased)
        ),
        FoldError::NotTheOpenGeneration { key: 0, .. }
    ));
}

#[test]
fn a_candidate_prepared_whose_record_failed_is_refused() {
    let base = sha("base");
    let mut fold = started();
    apply(&mut fold, &dispatch(ZETA, 0, &base));
    let start = attempt_started(&fold, ZETA, 0, 1, 0);
    apply(&mut fold, &start);

    accepts(&fold, &candidate_prepared(ZETA, 0, &base));

    let mut failed = candidate_prepared(ZETA, 0, &base);
    let data = candidate_prepared_mut(&mut failed);
    data.attempt.failure = Some(crate::events::FailureRecord {
        kind: crate::ladder::FailureKind::GateFailed,
        origin: crate::ladder::FailureOrigin::Worker,
        reason: "gate `clippy` failed".to_owned(),
        detail: None,
    });

    let error = refuse(&fold, &failed);
    assert!(
        matches!(error, FoldError::InconsistentRecord { .. }),
        "the fold accepted a successful settlement whose record failed: {error:?}"
    );
    assert!(
        format!("{error}").contains("succeeded"),
        "the refusal must say what it required: {error}"
    );

    let generation = fold
        .task(ZETA)
        .and_then(|task| task.generations.first())
        .expect("the generation is open");
    assert!(generation.candidate.is_none());
}

#[test]
fn a_candidate_prepared_whose_review_did_not_pass_is_refused() {
    for outcome in [ReviewPassOutcome::Failed, ReviewPassOutcome::Unavailable] {
        let base = sha("base");
        let mut fold = started();
        apply(&mut fold, &dispatch(ZETA, 0, &base));
        let start = attempt_started(&fold, ZETA, 0, 1, 0);
        apply(&mut fold, &start);

        accepts(&fold, &candidate_prepared(ZETA, 0, &base));

        let mut judged = candidate_prepared(ZETA, 0, &base);
        let data = candidate_prepared_mut(&mut judged);
        assert!(data.attempt.failure.is_none());
        data.attempt
            .reviews
            .last_mut()
            .expect("the premise carries the primary pass")
            .outcome = outcome;

        let error = refuse(&fold, &judged);
        assert!(
            matches!(error, FoldError::InconsistentRecord { .. }),
            "a `{outcome:?}` review was settled as a success: {error:?}"
        );
        let text = format!("{error}");
        assert!(
            text.contains("review outcomes") && text.contains(&format!("{outcome:?}")),
            "the refusal must name the outcome that decided it: {text}"
        );

        let generation = fold
            .task(ZETA)
            .and_then(|task| task.generations.first())
            .expect("the generation is open");
        assert!(generation.candidate.is_none());
    }
}

fn reviews_off_started() -> TopologyFold {
    let plan = plan();
    let unauthenticated = RunStarted4 {
        reviews: ReviewPlan {
            second_opinion: vec![None; plan.tasks.len()],
            ..ReviewPlan::default()
        },
        registry_digest: String::new(),
        ..run_started_unauthenticated()
    };
    let digest = TaskRegistry::originals_with_agents(
        &plan,
        &unauthenticated.registry_record(),
        &unauthenticated.probed_agents,
    )
    .expect("a review-free record derives a registry")
    .digest();
    let event = ev(TopologyEventBody::RunStarted {
        data: Box::new(RunStarted4 {
            registry_digest: digest,
            ..unauthenticated
        }),
    });
    let mut fold = TopologyFold::new(inputs());
    apply(&mut fold, &event);
    fold
}

type ObligationRow = (
    &'static str,
    TopologyFold,
    TaskKey,
    Vec<(&'static str, ReviewPassOutcome)>,
    Vec<(&'static str, Vec<(&'static str, ReviewPassOutcome)>)>,
);

fn prepared_with_passes(
    key: TaskKey,
    base: &CommitSha,
    passes: &[(&str, ReviewPassOutcome)],
) -> TopologyEvent {
    let mut event = candidate_prepared(key, 0, base);
    let data = candidate_prepared_mut(&mut event);
    data.attempt.reviews = passes
        .iter()
        .map(|(pass, outcome)| review_pass(pass, *outcome))
        .collect();
    event
}

fn in_flight_at(fold: &mut TopologyFold, key: TaskKey, base: &CommitSha) {
    apply(fold, &dispatch(key, 0, base));
    let start = attempt_started(fold, key, 0, 1, 0);
    apply(fold, &start);
}

#[test]
fn candidate_success_is_judged_against_the_tasks_frozen_review_plan() {
    let base = sha("base");
    const REVIEW: &str = "review";
    const SECOND: &str = "second-opinion";
    let pass = |name: &'static str| (name, ReviewPassOutcome::Passed);

    let rows: Vec<ObligationRow> = vec![
        (
            "none configured",
            reviews_off_started(),
            ZETA,
            vec![],
            vec![
                ("a pass nobody configured", vec![pass(REVIEW)]),
                ("a second opinion nobody configured", vec![pass(SECOND)]),
            ],
        ),
        (
            "one configured",
            started(),
            ZETA,
            vec![pass(REVIEW)],
            vec![
                ("a lone second opinion", vec![pass(SECOND)]),
                ("no passes at all", vec![]),
                (
                    "the configured pass duplicated",
                    vec![pass(REVIEW), pass(REVIEW)],
                ),
                (
                    "a pass nobody configured, beside it",
                    vec![pass(REVIEW), pass(SECOND)],
                ),
                (
                    "a pass name nobody has ever configured",
                    vec![pass("security")],
                ),
                (
                    "the configured pass, failed",
                    vec![(REVIEW, ReviewPassOutcome::Failed)],
                ),
            ],
        ),
        (
            "two configured",
            started(),
            MID,
            vec![pass(REVIEW), pass(SECOND)],
            vec![
                ("the primary omitted", vec![pass(SECOND)]),
                ("the second opinion omitted", vec![pass(REVIEW)]),
                ("both in the other order", vec![pass(SECOND), pass(REVIEW)]),
                (
                    "one of the two failed",
                    vec![pass(REVIEW), (SECOND, ReviewPassOutcome::Failed)],
                ),
                (
                    "an unconfigured third",
                    vec![pass(REVIEW), pass(SECOND), pass("security")],
                ),
            ],
        ),
    ];

    for (label, mut fold, key, obliged, refusals) in rows {
        in_flight_at(&mut fold, key, &base);

        accepts(&fold, &prepared_with_passes(key, &base, &obliged));

        for (why, passes) in refusals {
            let error = refuse(&fold, &prepared_with_passes(key, &base, &passes));
            assert!(
                matches!(error, FoldError::InconsistentRecord { .. }),
                "{label}/{why}: refused as {error:?} rather than as a record disagreement"
            );
            let generation = fold
                .task(key)
                .and_then(|task| task.generations.first())
                .expect("the generation is open");
            assert!(generation.candidate.is_none(), "{label}/{why}");
        }
    }
}

#[test]
fn a_run_that_froze_verification_off_obliges_no_pass_whatever_it_resolved() {
    let base = sha("base");
    let plan = plan();
    let unauthenticated = RunStarted4 {
        reviews: ReviewPlan {
            enabled: Some(false),
            ..review_plan(plan.tasks.len())
        },
        registry_digest: String::new(),
        ..run_started_unauthenticated()
    };
    let digest = TaskRegistry::originals_with_agents(
        &plan,
        &unauthenticated.registry_record(),
        &unauthenticated.probed_agents,
    )
    .expect("the record derives a registry")
    .digest();
    let event = ev(TopologyEventBody::RunStarted {
        data: Box::new(RunStarted4 {
            registry_digest: digest,
            ..unauthenticated
        }),
    });

    for key in [ZETA, MID] {
        let mut fold = TopologyFold::new(inputs());
        apply(&mut fold, &event);

        let entry = fold
            .registry()
            .and_then(|registry| registry.get(key))
            .expect("a registered task")
            .clone();
        assert!(
            entry.reviews.primary.is_some(),
            "task {}: the fixture resolved no primary, so the flag is not what is under test",
            key.0
        );
        assert!(
            entry.reviews.obliged_lenses().is_empty(),
            "task {}: a run that judged nothing obliged a pass",
            key.0
        );

        in_flight_at(&mut fold, key, &base);
        accepts(&fold, &prepared_with_passes(key, &base, &[]));
        for present in [
            vec![("review", ReviewPassOutcome::Passed)],
            vec![("second-opinion", ReviewPassOutcome::Passed)],
        ] {
            let error = refuse(&fold, &prepared_with_passes(key, &base, &present));
            assert!(
                matches!(error, FoldError::InconsistentRecord { .. }),
                "task {}: a pass the run never configured was admitted: {error:?}",
                key.0
            );
        }
    }
}

#[test]
fn the_door_accepts_exactly_the_passes_the_frozen_entry_obliges() {
    let base = sha("base");
    for key in [ZETA, ALPHA, MID] {
        let mut fold = started();
        in_flight_at(&mut fold, key, &base);
        let entry = fold
            .registry()
            .and_then(|registry| registry.get(key))
            .expect("a registered task")
            .clone();
        let obliged: Vec<(&str, ReviewPassOutcome)> = entry
            .reviews
            .obliged_lenses()
            .iter()
            .map(|lens| (lens.name(), ReviewPassOutcome::Passed))
            .collect();
        accepts(&fold, &prepared_with_passes(key, &base, &obliged));
        assert!(
            !obliged.is_empty(),
            "task {} obliges nothing under a plan that enabled review",
            key.0
        );
        for dropped in 0..obliged.len() {
            let mut short = obliged.clone();
            short.remove(dropped);
            let error = refuse(&fold, &prepared_with_passes(key, &base, &short));
            assert!(
                matches!(error, FoldError::InconsistentRecord { .. }),
                "task {} without its pass {dropped} was admitted: {error:?}",
                key.0
            );
        }
    }
}

#[test]
fn an_attempt_finished_whose_record_says_success_is_refused() {
    let base = sha("base");
    let mut fold = started();
    apply(&mut fold, &dispatch(ZETA, 0, &base));
    let start = attempt_started(&fold, ZETA, 0, 1, 0);
    apply(&mut fold, &start);

    let closed = || AttemptSettlement::Closed {
        transition: SettlementTransition::Failed {
            halts_run: false,
            reason: "gate `clippy` failed".to_owned(),
        },
        lease: LeaseDisposition::PredictedReleased,
    };

    accepts(&fold, &settle(ZETA, 0, 1, closed()));

    let mut lying = settle(ZETA, 0, 1, closed());
    let data = attempt_finished_mut(&mut lying);
    *data.record = attempt_record(1);
    assert!(data.record.is_successful());

    let error = refuse(&fold, &lying);
    assert!(
        matches!(error, FoldError::InconsistentRecord { .. }),
        "a failure settled while its record reported success: {error:?}"
    );
    assert!(
        format!("{error}").contains("says the attempt succeeded"),
        "the refusal must say why: {error}"
    );
}

#[test]
fn an_attempt_finished_whose_record_names_another_attempt_is_refused() {
    let base = sha("base");
    let mut fold = started();
    apply(&mut fold, &dispatch(ZETA, 0, &base));
    let start = attempt_started(&fold, ZETA, 0, 1, 0);
    apply(&mut fold, &start);

    let closed = || AttemptSettlement::Closed {
        transition: SettlementTransition::Failed {
            halts_run: false,
            reason: "gate `clippy` failed".to_owned(),
        },
        lease: LeaseDisposition::PredictedReleased,
    };
    accepts(&fold, &settle(ZETA, 0, 1, closed()));

    for named in [0, 2, 9] {
        let mut misattributed = settle(ZETA, 0, 1, closed());
        let data = attempt_finished_mut(&mut misattributed);
        data.record.attempt = named;

        let error = refuse(&fold, &misattributed);
        assert!(
            matches!(
                error,
                FoldError::WrongAttempt {
                    attempt, ref expected, ..
                } if attempt == named && expected == "1"
            ),
            "a settlement carried attempt {named}'s record on attempt 1's line: {error:?}"
        );
    }
}

#[test]
fn a_successful_attempt_charges_its_rung_live_and_on_replay() {
    let base = sha("base");

    for (label, failures_first) in [("first-attempt success", 0), ("second-attempt success", 1)] {
        let mut live = started();
        let mut trace = vec![run_started_event()];

        let mut generation = 0;
        for _ in 0..failures_first {
            push(&mut live, &mut trace, dispatch(ZETA, generation, &base));
            let start = attempt_started(&live, ZETA, generation, 1, 0);
            push(&mut live, &mut trace, start);
            push(
                &mut live,
                &mut trace,
                settle(
                    ZETA,
                    generation,
                    1,
                    AttemptSettlement::Closed {
                        transition: SettlementTransition::Retry,
                        lease: LeaseDisposition::PredictedReleased,
                    },
                ),
            );
            generation += 1;
        }

        push(&mut live, &mut trace, dispatch(ZETA, generation, &base));
        let start = attempt_started(&live, ZETA, generation, 1, 0);
        push(&mut live, &mut trace, start);
        push(
            &mut live,
            &mut trace,
            candidate_prepared(ZETA, generation, &base),
        );

        let expected = failures_first + 1;
        let counted = live
            .task(ZETA)
            .map(|task| task.attempts_on_rung)
            .expect("the task is registered");
        assert_eq!(
            counted, expected,
            "{label}: the rung counts {counted} attempt(s) and {expected} were spent. \
                 `candidate_prepared` is the successful settlement, and a settlement that \
                 does not charge leaves an operator a free attempt on a rung already paid \
                 for"
        );

        let replayed = TopologyFold::replay(inputs(), &trace).expect("the trace replays");
        assert_eq!(
            replayed.task(ZETA).map(|task| task.attempts_on_rung),
            Some(expected),
            "{label}: the live fold counted {expected} and a replay of its own log did \
                 not — one fold, not two"
        );
    }
}

#[test]
fn a_candidate_is_prepared_by_the_generation_whose_attempt_is_in_flight() {
    let base = sha("base");
    let mut fold = started();
    apply(&mut fold, &dispatch(ZETA, 0, &base));
    let start = attempt_started(&fold, ZETA, 0, 1, 0);
    apply(&mut fold, &start);

    accepts(&fold, &candidate_prepared(ZETA, 0, &base));

    assert!(matches!(
        refuse(&fold, &candidate_prepared(ZETA, 1, &base)),
        FoldError::NotTheOpenGeneration {
            key: 0,
            generation: 1,
            ..
        }
    ));
    assert!(matches!(
        refuse(&fold, &candidate_prepared(ALPHA, 0, &base)),
        FoldError::NotTheOpenGeneration { key: 1, .. }
    ));

    let mut reparented = candidate_prepared(ZETA, 0, &base);
    if let TopologyEventBody::CandidatePrepared { data } = &mut reparented.body {
        data.parent_sha = sha("elsewhere");
    }
    assert!(matches!(
        refuse(&fold, &reparented),
        FoldError::InconsistentRecord { .. }
    ));
    let moved_base = candidate_prepared(ZETA, 0, &sha("another-base"));
    assert!(matches!(
        refuse(&fold, &moved_base),
        FoldError::InconsistentRecord { .. }
    ));

    let mut inconsistent_region = candidate_prepared(ZETA, 0, &base);
    if let TopologyEventBody::CandidatePrepared { data } = &mut inconsistent_region.body {
        data.lease_effect = CandidateLeaseEffect::ReplacesPredicted { paths: region(MID) };
    }
    assert!(matches!(
        refuse(&fold, &inconsistent_region),
        FoldError::InconsistentRecord { .. }
    ));

    let mut widening = candidate_prepared(ZETA, 0, &base);
    if let TopologyEventBody::CandidatePrepared { data } = &mut widening.body {
        data.lease_effect = CandidateLeaseEffect::WidensLineage {
            root: ALPHA,
            paths: region(ZETA),
        };
    }
    assert!(matches!(
        refuse(&fold, &widening),
        FoldError::InconsistentRecord { .. }
    ));

    for wrong in [0, 2, 9] {
        let mut misattributed = candidate_prepared(ZETA, 0, &base);
        if let TopologyEventBody::CandidatePrepared { data } = &mut misattributed.body {
            *data.attempt = attempt_record(wrong);
        }
        assert!(
            matches!(
                refuse(&fold, &misattributed),
                FoldError::WrongAttempt {
                    kind: "candidate_prepared",
                    key: 0,
                    ..
                }
            ),
            "a candidate attributed to attempt {wrong} of a generation that ran 1 was folded"
        );
    }

    apply(&mut fold, &candidate_prepared(ZETA, 0, &base));
    let leases = fold.leases().expect("started");
    assert!(leases.holds(LeaseOwner::Candidate {
        key: ZETA,
        generation: GenerationId(0)
    }));
    assert!(!leases.holds(LeaseOwner::Generation {
        key: ZETA,
        generation: GenerationId(0)
    }));
    assert_eq!(fold.task_state(ZETA), Some(TaskState::AwaitingMerge));

    assert!(matches!(
        refuse(&fold, &candidate_prepared(ZETA, 0, &base)),
        FoldError::NotTheOpenGeneration { key: 0, .. }
    ));
    let mut second = candidate_prepared(ZETA, 0, &base);
    if let TopologyEventBody::CandidatePrepared { data } = &mut second.body {
        data.commit_sha = sha("a-second-commit");
        data.candidate_ref = git_ref("candidates/0/0-again");
    }
    assert!(
        matches!(
            refuse(&fold, &second),
            FoldError::NotTheOpenGeneration { key: 0, .. }
        ),
        "a second candidate replaced the first and left it abandoned"
    );
    let mut promotes_second = candidate_created(ZETA, 0);
    if let TopologyEventBody::TaskCandidateCreated { data } = &mut promotes_second.body {
        data.candidate.commit_sha = sha("a-second-commit");
        data.candidate.candidate_ref = git_ref("candidates/0/0-again");
    }
    assert!(matches!(
        refuse(&fold, &promotes_second),
        FoldError::InconsistentRecord { .. }
    ));
    accepts(&fold, &candidate_created(ZETA, 0));
}

#[test]
fn a_candidate_names_the_attempt_that_produced_it_live_and_on_replay() {
    let base = sha("base");
    let mut live = started();
    let mut trace = vec![run_started_event()];
    let push = |live: &mut TopologyFold, trace: &mut Vec<TopologyEvent>, event: TopologyEvent| {
        apply(live, &event);
        trace.push(event);
    };
    push(&mut live, &mut trace, dispatch(ALPHA, 0, &base));
    let start = attempt_started(&live, ALPHA, 0, 1, 0);
    push(&mut live, &mut trace, start);
    push(
        &mut live,
        &mut trace,
        settle(
            ALPHA,
            0,
            1,
            AttemptSettlement::Retained {
                retained_session: SessionId("sess-ÜNI-0042".to_owned()),
                retained_incarnation: Epoch(0),
            },
        ),
    );
    let retry = ev(TopologyEventBody::AttemptStarted {
        data: AttemptStarted4 {
            key: ALPHA,
            generation: GenerationId(0),
            attempt: AttemptNumber(2),
            rung: 0,
            binding: frozen_binding(&live, ALPHA, 0),
            pool: None,
            resume_session: Some(SessionId("sess-ÜNI-0042".to_owned())),
            materialization_observed: None,
        },
    });
    push(&mut live, &mut trace, retry);

    assert!(matches!(
        refuse(&live, &candidate_prepared_at(ALPHA, 0, 1, &base)),
        FoldError::WrongAttempt { .. }
    ));
    accepts(&live, &candidate_prepared_at(ALPHA, 0, 2, &base));

    let bytes = |trace: &[TopologyEvent]| -> Vec<u8> {
        let mut log = Vec::new();
        for event in trace {
            log.extend_from_slice(serde_json::to_string(event).expect("serialize").as_bytes());
            log.push(b'\n');
        }
        log
    };
    let mut hostile = trace.clone();
    hostile.push(candidate_prepared_at(ALPHA, 0, 1, &base));
    let parsed = TopologyFold::parse_log(&bytes(&hostile)).expect("the log parses");
    assert!(matches!(
        TopologyFold::replay(inputs(), &parsed)
            .expect_err("a misattributed candidate is refused on replay"),
        FoldError::WrongAttempt { .. }
    ));

    push(
        &mut live,
        &mut trace,
        candidate_prepared_at(ALPHA, 0, 2, &base),
    );
    let parsed = TopologyFold::parse_log(&bytes(&trace)).expect("the log parses");
    let replayed = TopologyFold::replay(inputs(), &parsed).expect("the authoritative log replays");
    assert_eq!(live.state(), replayed.state());
}

#[test]
fn a_promotion_names_the_candidate_that_was_prepared() {
    let base = sha("base");
    let mut fold = started();
    apply(&mut fold, &dispatch(ZETA, 0, &base));
    let start = attempt_started(&fold, ZETA, 0, 1, 0);
    apply(&mut fold, &start);

    assert!(matches!(
        refuse(&fold, &candidate_created(ZETA, 0)),
        FoldError::NotTheOpenGeneration { key: 0, .. }
    ));
    apply(&mut fold, &candidate_prepared(ZETA, 0, &base));
    accepts(&fold, &candidate_created(ZETA, 0));

    let mismatched = |mutate: fn(&mut CandidateRef)| {
        let mut candidate = candidate_of(ZETA, 0);
        mutate(&mut candidate);
        ev(TopologyEventBody::TaskCandidateCreated {
            data: TaskCandidateCreated { candidate },
        })
    };
    assert!(matches!(
        refuse(
            &fold,
            &mismatched(|candidate| candidate.commit_sha = sha("smuggled"))
        ),
        FoldError::InconsistentRecord { .. }
    ));
    assert!(matches!(
        refuse(
            &fold,
            &mismatched(|candidate| candidate.candidate_ref = git_ref("candidates/9/9"))
        ),
        FoldError::InconsistentRecord { .. }
    ));
    assert!(matches!(
        refuse(
            &fold,
            &mismatched(|candidate| candidate.generation = GenerationId(1))
        ),
        FoldError::NotTheOpenGeneration { .. }
    ));
    assert!(matches!(
        refuse(&fold, &mismatched(|candidate| candidate.key = ALPHA)),
        FoldError::NotTheOpenGeneration { key: 1, .. }
    ));

    apply(&mut fold, &candidate_created(ZETA, 0));
    assert_eq!(fold.queue().expect("started").len(), 1);
    assert_eq!(
        fold.task(ZETA).expect("zeta").generations[0].class,
        GenerationClass::Closed
    );
}
