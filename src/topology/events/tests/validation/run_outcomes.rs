use super::*;

pub(super) fn run_a_halt_is_attributed_to_the_key_its_carrier_names() {
    for key in [0, 1, 5, 19, 4_294_967_295] {
        let failure = HaltCarrier::TaskFailure {
            key: TaskKey(key),
            generation: GenerationId(2),
            attempt: AttemptNumber(3),
        };
        assert_eq!(failure.key(), TaskKey(key));
        let declined = HaltCarrier::DeclinedQuestion {
            key: TaskKey(key),
            question: QuestionId::from("q-park-0007"),
        };
        assert_eq!(declined.key(), TaskKey(key));
    }
    for key in [0, 11, 4_294_967_295] {
        let body = TopologyEventBody::AttemptFinished {
            data: Box::new(AttemptFinished4 {
                key: TaskKey(key),
                generation: GenerationId(2),
                attempt: AttemptNumber(3),
                record: Box::new(attempt_record()),
                settlement: AttemptSettlement::Closed {
                    transition: SettlementTransition::Failed {
                        halts_run: true,
                        reason: "  ladder exhausted  ".to_owned(),
                    },
                    lease: LeaseDisposition::PredictedReleased,
                },
            }),
        };
        assert_eq!(
            body.halt_carrier().map(|carrier| carrier.key()),
            Some(TaskKey(key))
        );
    }
}

pub(super) fn run_a_budget_stop_is_scoped_to_the_exact_epoch_that_hit_the_ceiling() {
    for epoch in [0, 1, 2, 3, 4, 7, 8, 15, 16, 255, 256, u32::MAX] {
        for budget in [BudgetKind::Run, BudgetKind::Task] {
            let event = BudgetExceeded4 {
                epoch: Epoch(epoch),
                budget,
                limit_usd: 50.0,
                spent_usd: 51.25,
                key: Some(task_key(4)),
            };
            assert_eq!(
                event.stop(),
                BudgetStop {
                    epoch: Epoch(epoch),
                    budget,
                },
                "the stop for epoch {epoch} is not that epoch's"
            );
        }
    }
    let event = BudgetExceeded4 {
        epoch: Epoch(4),
        budget: BudgetKind::Run,
        limit_usd: 50.0,
        spent_usd: 51.25,
        key: None,
    };
    assert_eq!(event.stop().epoch, Epoch(4));
    assert_ne!(event.stop().epoch, Epoch(0));
}

fn finished_with(settlement: AttemptSettlement) -> TopologyEventBody {
    TopologyEventBody::AttemptFinished {
        data: Box::new(AttemptFinished4 {
            key: task_key(5),
            generation: GenerationId(2),
            attempt: AttemptNumber(3),
            record: Box::new(attempt_record()),
            settlement,
        }),
    }
}

pub(super) fn run_exactly_two_carriers_can_halt_a_run_and_only_when_their_policy_says_so() {
    let halting = [
        (
            finished_with(AttemptSettlement::Closed {
                transition: SettlementTransition::Failed {
                    halts_run: true,
                    reason: "  ladder exhausted  ".to_owned(),
                },
                lease: LeaseDisposition::PredictedReleased,
            }),
            HaltCarrier::TaskFailure {
                key: task_key(5),
                generation: GenerationId(2),
                attempt: AttemptNumber(3),
            },
        ),
        (
            answered_with(Answer4::Declined {
                decline_halts_run: true,
            }),
            HaltCarrier::DeclinedQuestion {
                key: task_key(3),
                question: QuestionId::from("q-park-0007"),
            },
        ),
    ];
    for (body, carrier) in halting {
        assert_eq!(
            body.halt_carrier(),
            Some(carrier.clone()),
            "{}",
            body.kind()
        );
        assert_eq!(carrier.key(), body.key().expect("a halt is attributed"));
    }

    let non_halting = vec![
        finished_with(AttemptSettlement::Closed {
            transition: SettlementTransition::Failed {
                halts_run: false,
                reason: "  ladder exhausted, run continues  ".to_owned(),
            },
            lease: LeaseDisposition::PredictedReleased,
        }),
        finished_with(AttemptSettlement::Closed {
            transition: SettlementTransition::Deferred {
                defers: 2,
                reason: "rate limited".to_owned(),
            },
            lease: LeaseDisposition::PredictedReleased,
        }),
        finished_with(AttemptSettlement::Closed {
            transition: SettlementTransition::Parked {
                question: frozen_question("q-park-0008", task_key(5)),
            },
            lease: LeaseDisposition::PredictedReleased,
        }),
        finished_with(AttemptSettlement::Closed {
            transition: SettlementTransition::Retry,
            lease: LeaseDisposition::PredictedRetained,
        }),
        finished_with(AttemptSettlement::Closed {
            transition: SettlementTransition::Escalated { rung: 1 },
            lease: LeaseDisposition::PredictedReleased,
        }),
        finished_with(AttemptSettlement::Closed {
            transition: SettlementTransition::Succeeded,
            lease: LeaseDisposition::LineageHeld,
        }),
        finished_with(AttemptSettlement::Retained {
            retained_session: SessionId("sess-ÜNI-0042".to_owned()),
            retained_incarnation: Epoch(5),
        }),
        answered_with(Answer4::Declined {
            decline_halts_run: false,
        }),
        answered_with(Answer4::Answered {
            option_index: 0,
            binding_override: None,
        }),
        TopologyEventBody::MergeVerificationUnavailable {
            data: MergeVerificationUnavailable {
                sequence: SequenceId(6),
                cause: UnavailableCause::HumanRequired {
                    verdict: "  a licence question  ".to_owned(),
                },
                outcome: UnavailableOutcome::Parked {
                    question: frozen_question("q-verify-0001", task_key(2)),
                },
                reviews: unavailable_reviews(),
            },
        },
        TopologyEventBody::GenerationClosed {
            data: GenerationClosed {
                key: task_key(6),
                generation: GenerationId(3),
                reason: GenerationCloseReason::RunEnding {
                    outcome: RunOutcome::Halted,
                },
                lease: LeaseDisposition::PredictedReleased,
            },
        },
    ];
    for body in non_halting {
        assert_eq!(body.halt_carrier(), None, "{} halted the run", body.kind());
    }

    for body in every_kind() {
        assert_eq!(body.halt_carrier(), None, "{}", body.kind());
    }
}

pub(super) fn run_a_settlement_retains_a_session_only_when_it_retained_the_generation() {
    let retained = AttemptFinished4 {
        key: task_key(5),
        generation: GenerationId(2),
        attempt: AttemptNumber(3),
        record: Box::new(attempt_record()),
        settlement: AttemptSettlement::Retained {
            retained_session: SessionId("sess-ÜNI-0042".to_owned()),
            retained_incarnation: Epoch(5),
        },
    };
    assert_eq!(
        retained.retained(),
        Some((&SessionId("sess-ÜNI-0042".to_owned()), Epoch(5)))
    );
    assert!(!retained.halts_run());

    for transition in [
        SettlementTransition::Succeeded,
        SettlementTransition::Retry,
        SettlementTransition::Escalated { rung: 1 },
        SettlementTransition::Deferred {
            defers: 1,
            reason: "rate limited".to_owned(),
        },
        SettlementTransition::Parked {
            question: frozen_question("q", task_key(5)),
        },
        SettlementTransition::Failed {
            halts_run: true,
            reason: "gone".to_owned(),
        },
    ] {
        let halting = matches!(transition, SettlementTransition::Failed { .. });
        let closed = AttemptFinished4 {
            settlement: AttemptSettlement::Closed {
                transition,
                lease: LeaseDisposition::PredictedReleased,
            },
            ..retained.clone()
        };
        assert_eq!(closed.retained(), None);
        assert_eq!(closed.halts_run(), halting);
    }
}
