use super::*;

pub(super) fn run_an_attempt_starts_in_the_open_generation_at_the_next_number() {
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

pub(super) fn run_a_retained_session_belongs_to_the_incarnation_that_retained_it() {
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

pub(super) fn run_an_attempt_runs_the_frozen_binding_or_the_validated_override() {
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
