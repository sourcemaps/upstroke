use super::*;

pub(super) fn run_an_answer_names_an_open_question_of_that_task_and_an_option_it_offered() {
    let mut fold = started();
    apply(&mut fold, &raised("q-park-Ünicode", ZETA));

    assert!(matches!(
        refuse(
            &fold,
            &answered(
                ZETA,
                "q-invented",
                Answer4::Answered {
                    option_index: 0,
                    binding_override: None
                }
            )
        ),
        FoldError::WrongQuestion { .. }
    ));
    assert!(matches!(
        refuse(
            &fold,
            &answered(
                ALPHA,
                "q-park-Ünicode",
                Answer4::Answered {
                    option_index: 0,
                    binding_override: None
                }
            )
        ),
        FoldError::WrongQuestion { .. }
    ));
    for option_index in [3, 4, 99] {
        assert!(matches!(
            refuse(
                &fold,
                &answered(
                    ZETA,
                    "q-park-Ünicode",
                    Answer4::Answered {
                        option_index,
                        binding_override: None
                    }
                )
            ),
            FoldError::WrongQuestion { .. }
        ));
    }
    for option_index in 0..3 {
        accepts(
            &fold,
            &answered(
                ZETA,
                "q-park-Ünicode",
                Answer4::Answered {
                    option_index,
                    binding_override: None,
                },
            ),
        );
    }

    let mismatched = answered(
        ZETA,
        "q-park-Ünicode",
        Answer4::Answered {
            option_index: 1,
            binding_override: Some(BindingOverride {
                key: ZETA,
                question: QuestionId::from("q-park-Ünicode"),
                option_index: 2,
                agent: "copilot".to_owned(),
                model: "gpt-5.6".to_owned(),
                effort: Effort::Low,
            }),
        },
    );
    assert!(matches!(
        refuse(&fold, &mismatched),
        FoldError::InconsistentRecord { .. }
    ));

    apply(
        &mut fold,
        &answered(
            ZETA,
            "q-park-Ünicode",
            Answer4::Answered {
                option_index: 1,
                binding_override: None,
            },
        ),
    );
    let error = refuse(
        &fold,
        &answered(
            ZETA,
            "q-park-Ünicode",
            Answer4::Answered {
                option_index: 0,
                binding_override: None,
            },
        ),
    );
    let FoldError::WrongQuestion { detail, .. } = error else {
        panic!("an already-answered question must be refused as one");
    };
    assert!(
        detail.contains("already been answered"),
        "the refusal has to distinguish an answered question from an invented one: {detail}"
    );
    assert!(matches!(
        refuse(&fold, &raised("q-park-Ünicode", ALPHA)),
        FoldError::WrongQuestion { .. }
    ));
}

pub(super) fn run_a_decline_fails_its_task_and_halts_only_when_its_recorded_policy_says_so() {
    let mut lenient = started();
    apply(&mut lenient, &raised("q-park-Ünicode", ZETA));
    apply(
        &mut lenient,
        &answered(
            ZETA,
            "q-park-Ünicode",
            Answer4::Declined {
                decline_halts_run: false,
            },
        ),
    );
    assert_eq!(lenient.task_state(ZETA), Some(TaskState::Failed));
    assert_eq!(lenient.halted_at(), None);

    let mut halting = started();
    apply(&mut halting, &raised("q-park-Ünicode", ZETA));
    apply(
        &mut halting,
        &answered(
            ZETA,
            "q-park-Ünicode",
            Answer4::Declined {
                decline_halts_run: true,
            },
        ),
    );
    assert_eq!(halting.task_state(ZETA), Some(TaskState::Failed));
    assert_eq!(halting.halted_at(), Some(ZETA));
}

pub(super) fn run_an_answer_is_refused_after_a_halt_or_a_budget_stop_in_the_same_epoch() {
    let base = sha("base");
    let mut budget = started();
    apply(&mut budget, &raised("q-park-Ünicode", ZETA));
    apply(&mut budget, &budget_exceeded(0, Some(ZETA)));
    let answer = answered(
        ZETA,
        "q-park-Ünicode",
        Answer4::Answered {
            option_index: 0,
            binding_override: None,
        },
    );
    assert_eq!(
        refuse(&budget, &answer),
        FoldError::RunEnding {
            kind: "question_answered",
            what: "the budget stop",
        }
    );
    apply(&mut budget, &resume(container_runner()));
    accepts(&budget, &answer);

    let mut halted = started();
    apply(&mut halted, &dispatch(ALPHA, 0, &base));
    let start = attempt_started(&halted, ALPHA, 0, 1, 0);
    apply(&mut halted, &start);
    apply(&mut halted, &raised("q-park-Ünicode", ZETA));
    apply(
        &mut halted,
        &settle(
            ALPHA,
            0,
            1,
            AttemptSettlement::Closed {
                transition: SettlementTransition::Failed {
                    halts_run: true,
                    reason: "  the ladder ran out  ".to_owned(),
                },
                lease: LeaseDisposition::PredictedReleased,
            },
        ),
    );
    assert_eq!(
        refuse(&halted, &answer),
        FoldError::RunEnding {
            kind: "question_answered",
            what: "a halting settlement",
        }
    );
    apply(&mut halted, &resume(container_runner()));
    assert_eq!(halted.halted_at(), Some(ALPHA));
    assert_eq!(halted.epoch(), Some(Epoch(1)));
    accepts(&halted, &answer);
    assert_eq!(
        refuse(
            &halted,
            &ev(TopologyEventBody::DeferWaitElapsed {
                data: DeferWaitElapsed4 {
                    waited_ms: 30_000,
                    round: 1,
                },
            })
        ),
        FoldError::RunEnding {
            kind: "defer_wait_elapsed",
            what: "a halting settlement",
        },
        "the resume that reopened the answer door also reopened the wait's"
    );
}
