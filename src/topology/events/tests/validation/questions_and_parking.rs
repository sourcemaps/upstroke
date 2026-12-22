use super::*;

pub(super) fn run_an_answer_and_its_override_must_name_the_same_question_task_and_option() {
    let outer_keys = [3_u32, 4, 12];
    let other_keys = [5_u32, 12, 4];
    let options = [(2_u32, 10_u32), (0, 8), (7, 15)];
    let questions = [
        ("q-park-0007", "q-park-0005"),
        ("q-park-0007", "q-park-0017"),
        ("q-park-0000", "q-park-0000-b"),
    ];
    let mut cells = 0_u32;
    for index in 0..outer_keys.len() {
        let (chosen_option, other_option) = options[index];
        let (asked, other_question) = questions[index];
        for same_question in [true, false] {
            for same_key in [true, false] {
                for same_option in [true, false] {
                    let answered = QuestionAnswered4 {
                        key: task_key(outer_keys[index]),
                        question: QuestionId::from(asked),
                        answer: Answer4::Answered {
                            option_index: chosen_option,
                            binding_override: Some(BindingOverride {
                                key: if same_key {
                                    task_key(outer_keys[index])
                                } else {
                                    task_key(other_keys[index])
                                },
                                question: QuestionId::from(if same_question {
                                    asked
                                } else {
                                    other_question
                                }),
                                option_index: if same_option {
                                    chosen_option
                                } else {
                                    other_option
                                },
                                agent: "codex".to_owned(),
                                model: "gpt-5.6-sol".to_owned(),
                                effort: Effort::XHigh,
                            }),
                        },
                        via: "terminal".to_owned(),
                        text: None,
                    };
                    cells += 1;
                    let expected = if !same_question {
                        Err(AnswerDefect::OverrideNamesAnotherQuestion)
                    } else if !same_key {
                        Err(AnswerDefect::OverrideNamesAnotherTask)
                    } else if !same_option {
                        Err(AnswerDefect::OverrideNamesAnotherOption)
                    } else {
                        Ok(())
                    };
                    assert_eq!(
                        answered.self_consistency(),
                        expected,
                        "question {same_question}, key {same_key}, option {same_option}, \
                     values {index}"
                    );
                }
            }
        }
    }
    assert_eq!(cells, 3 * 2 * 2 * 2, "the grid was not crossed in full");

    for answer in [
        Answer4::Answered {
            option_index: 0,
            binding_override: None,
        },
        Answer4::Declined {
            decline_halts_run: true,
        },
        Answer4::Declined {
            decline_halts_run: false,
        },
    ] {
        let TopologyEventBody::QuestionAnswered { data } = answered_with(answer) else {
            panic!("answered_with must build a question_answered event")
        };
        assert_eq!(data.self_consistency(), Ok(()));
    }
}

pub(super) fn run_a_question_is_complete_only_when_it_can_actually_be_answered() {
    let complete = frozen_question("q-park-0007", task_key(3));
    assert!(complete.is_complete());

    let mut no_options = complete.clone();
    no_options.options.clear();
    assert!(!no_options.is_complete());

    let mut no_context = complete.clone();
    no_context.context = "   ".to_owned();
    assert!(!no_context.is_complete());

    let mut no_id = complete.clone();
    no_id.id = QuestionId::from("  ");
    assert!(!no_id.is_complete());

    let mut one_option = complete;
    one_option.options = vec!["proceed".to_owned()];
    assert!(one_option.is_complete());
}

pub(super) fn run_a_human_finding_always_parks_and_a_park_always_carries_an_answerable_question() {
    let causes = [
        UnavailableCause::HumanRequired {
            verdict: "  a licence question  ".to_owned(),
        },
        UnavailableCause::Infrastructure {
            kind: InfrastructureKind::RateLimited,
        },
        UnavailableCause::Infrastructure {
            kind: InfrastructureKind::ReviewUnavailable,
        },
        UnavailableCause::Infrastructure {
            kind: InfrastructureKind::ReviewerTimeout,
        },
        UnavailableCause::Infrastructure {
            kind: InfrastructureKind::RunnerSpawnFailure,
        },
        UnavailableCause::Infrastructure {
            kind: InfrastructureKind::Other {
                detail: "  the registry returned 503  ".to_owned(),
            },
        },
    ];
    let mut incomplete = frozen_question("q-verify-0001", task_key(2));
    incomplete.options.clear();
    let outcomes = [
        UnavailableOutcome::Deferred { defers: 0 },
        UnavailableOutcome::Deferred { defers: 3 },
        UnavailableOutcome::Parked {
            question: frozen_question("q-verify-0001", task_key(2)),
        },
        UnavailableOutcome::Parked {
            question: incomplete,
        },
    ];

    for cause in &causes {
        for outcome in &outcomes {
            let event = MergeVerificationUnavailable {
                sequence: SequenceId(6),
                cause: cause.clone(),
                outcome: outcome.clone(),
                reviews: unavailable_reviews(),
            };
            let human = matches!(cause, UnavailableCause::HumanRequired { .. });
            let parked = matches!(outcome, UnavailableOutcome::Parked { .. });
            let answerable = match outcome {
                UnavailableOutcome::Parked { question } => question.is_complete(),
                UnavailableOutcome::Deferred { .. } => true,
            };
            let expected = if human && !parked {
                Err(UnavailableDefect::HumanRequiredWithoutPark)
            } else if parked && !answerable {
                Err(UnavailableDefect::ParkedWithoutCompleteQuestion)
            } else {
                Ok(())
            };
            assert_eq!(
                event.self_consistency(),
                expected,
                "cause {cause:?}, outcome {outcome:?}"
            );
        }
    }
}

pub(super) fn run_every_infrastructure_kind_is_distinguishable_on_the_wire() {
    let kinds = [
        InfrastructureKind::RateLimited,
        InfrastructureKind::ReviewUnavailable,
        InfrastructureKind::ReviewerTimeout,
        InfrastructureKind::RunnerSpawnFailure,
        InfrastructureKind::Other {
            detail: "  the registry returned 503  ".to_owned(),
        },
        InfrastructureKind::Other {
            detail: "a different outage".to_owned(),
        },
    ];
    let mut rendered: Vec<String> = kinds
        .iter()
        .map(|kind| serde_json::to_string(kind).expect("serialize"))
        .collect();
    for (kind, json) in kinds.iter().zip(&rendered) {
        assert_eq!(
            &serde_json::from_str::<InfrastructureKind>(json).expect("deserialize"),
            kind
        );
    }
    let before = rendered.len();
    rendered.sort();
    rendered.dedup();
    assert_eq!(rendered.len(), before, "two outages serialize identically");
}
