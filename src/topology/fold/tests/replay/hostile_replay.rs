use super::*;

#[allow(clippy::too_many_lines)]
fn one_field_invalid(event: &TopologyEvent) -> Vec<(String, TopologyEvent)> {
    let mut out = Vec::new();
    let mut case = |label: &str, body: TopologyEventBody| {
        out.push((format!("{}/{label}", event.body.kind()), ev(body)));
    };
    match &event.body {
        TopologyEventBody::RunStarted { data } => {
            let mut moved = data.clone();
            moved.registry_digest = format!(
                "{}0",
                &data.registry_digest[..data.registry_digest.len() - 1]
            );
            case(
                "registry_digest",
                TopologyEventBody::RunStarted { data: moved },
            );
            let mut moved = data.clone();
            moved.normalized_plan_digest =
                "sha256:8888888888888888888888888888888888888888888888888888888888888888"
                    .to_owned();
            case(
                "normalized_plan_digest",
                TopologyEventBody::RunStarted { data: moved },
            );
        }
        TopologyEventBody::RunResumed { data } => {
            let mut moved = data.clone();
            if let Some(image) = moved.runner.image.as_mut() {
                image.reference = "ghcr.io/example/Another-Runner:2.1".to_owned();
            }
            case(
                "runner.image.reference",
                TopologyEventBody::RunResumed { data: moved },
            );
            let mut moved = data.clone();
            if let Some(volumes) = moved.runner.credential_volumes.as_mut() {
                volumes.insert("claude-code".to_owned(), "upstroke-creds-codex".to_owned());
            }
            case(
                "runner.credential_volumes",
                TopologyEventBody::RunResumed { data: moved },
            );
        }
        TopologyEventBody::TaskSpawned { data } => {
            let mut moved = data.clone();
            moved.spawn.key = TaskKey(moved.spawn.key.0 + 1);
            moved.spawn.entry.key = moved.spawn.key;
            case("key", TopologyEventBody::TaskSpawned { data: moved });
            let mut moved = data.clone();
            moved
                .spawn
                .entry
                .allowed_agents
                .push("an-unprobed-agent".to_owned());
            case(
                "allowed_agents",
                TopologyEventBody::TaskSpawned { data: moved },
            );
        }
        TopologyEventBody::TaskDispatched { data } => {
            let mut moved = data.clone();
            moved.generation = GenerationId(moved.generation.0 + 1);
            case(
                "generation",
                TopologyEventBody::TaskDispatched { data: moved },
            );
            let mut moved = data.clone();
            if let LeaseGrant::Predicted { paths } = &mut moved.lease {
                *paths = PathSet::Prefixes {
                    paths: vec![GitPath::from("src/somewhere-nobody-predicted")],
                };
                case(
                    "lease.paths",
                    TopologyEventBody::TaskDispatched { data: moved },
                );
            }
        }
        TopologyEventBody::AttemptStarted { data } => {
            let mut moved = data.clone();
            moved.attempt = AttemptNumber(moved.attempt.0 + 1);
            case("attempt", TopologyEventBody::AttemptStarted { data: moved });
            let mut moved = data.clone();
            moved.binding.agent = "an-agent-nobody-froze".to_owned();
            case(
                "binding.agent",
                TopologyEventBody::AttemptStarted { data: moved },
            );
        }
        TopologyEventBody::AttemptFinished { data } => {
            let mut moved = data.clone();
            moved.attempt = AttemptNumber(moved.attempt.0 + 1);
            case(
                "attempt",
                TopologyEventBody::AttemptFinished { data: moved },
            );
            let mut moved = data.clone();
            if let AttemptSettlement::Closed { lease, .. } = &mut moved.settlement {
                *lease = LeaseDisposition::LineageHeld;
                case(
                    "settlement.lease",
                    TopologyEventBody::AttemptFinished { data: moved },
                );
            }
            let mut moved = data.clone();
            if matches!(moved.settlement, AttemptSettlement::Retained { .. }) {
                moved.record.attempt = moved.record.attempt.saturating_add(1);
                case(
                    "record.attempt",
                    TopologyEventBody::AttemptFinished { data: moved },
                );
            }
            let mut moved = data.clone();
            if matches!(moved.settlement, AttemptSettlement::Retained { .. }) {
                moved.record.session_id = Some("sess-somebody-elses".to_owned());
                case(
                    "record.session_id",
                    TopologyEventBody::AttemptFinished { data: moved },
                );
            }
            let mut moved = data.clone();
            if matches!(moved.settlement, AttemptSettlement::Retained { .. }) {
                moved.record.failure = None;
                moved.record.reviews = vec![review_pass("review", ReviewPassOutcome::Passed)];
                case(
                    "record.claims-success",
                    TopologyEventBody::AttemptFinished { data: moved },
                );
            }
        }
        TopologyEventBody::AttemptInterrupted { data } => {
            let mut moved = data.clone();
            moved.generation = GenerationId(moved.generation.0 + 1);
            case(
                "generation",
                TopologyEventBody::AttemptInterrupted { data: moved },
            );
            let mut moved = data.clone();
            moved.lease = LeaseDisposition::PredictedRetained;
            case(
                "lease",
                TopologyEventBody::AttemptInterrupted { data: moved },
            );
        }
        TopologyEventBody::GenerationClosed { data } => {
            let mut moved = data.clone();
            moved.generation = GenerationId(moved.generation.0 + 1);
            case(
                "generation",
                TopologyEventBody::GenerationClosed { data: moved },
            );
        }
        TopologyEventBody::DeferWaitElapsed { .. } => {}
        TopologyEventBody::CandidatePrepared { data } => {
            let mut moved = data.clone();
            moved.attempt = Box::new(attempt_record(moved.attempt.attempt + 1));
            case(
                "attempt",
                TopologyEventBody::CandidatePrepared { data: moved },
            );
            let mut moved = data.clone();
            moved.parent_sha = sha("somewhere-else");
            case(
                "parent_sha",
                TopologyEventBody::CandidatePrepared { data: moved },
            );
            let mut moved = data.clone();
            moved.attempt.reviews.clear();
            case(
                "attempt.reviews",
                TopologyEventBody::CandidatePrepared { data: moved },
            );
        }
        TopologyEventBody::TaskCandidateCreated { data } => {
            let mut moved = data.clone();
            moved.candidate.commit_sha = sha("a-commit-nobody-prepared");
            case(
                "candidate.commit_sha",
                TopologyEventBody::TaskCandidateCreated { data: moved },
            );
        }
        TopologyEventBody::MergeVerificationStarted { data } => {
            let mut moved = data.clone();
            moved.sequence = SequenceId(moved.sequence.0 + 1);
            case(
                "sequence",
                TopologyEventBody::MergeVerificationStarted { data: moved },
            );
            let mut moved = data.clone();
            moved.candidate.commit_sha = sha("a-commit-nobody-prepared");
            case(
                "candidate.commit_sha",
                TopologyEventBody::MergeVerificationStarted { data: moved },
            );
        }
        TopologyEventBody::MergeVerificationUnavailable { data } => {
            let mut moved = data.clone();
            if let UnavailableOutcome::Deferred { defers } = &mut moved.outcome {
                *defers += 1;
                case(
                    "outcome.defers",
                    TopologyEventBody::MergeVerificationUnavailable { data: moved },
                );
            }
            let mut moved = data.clone();
            moved.sequence = SequenceId(moved.sequence.0 + 1);
            case(
                "sequence",
                TopologyEventBody::MergeVerificationUnavailable { data: moved },
            );
        }
        TopologyEventBody::MergeVerificationInterrupted { data } => {
            let mut moved = data.clone();
            moved.sequence = SequenceId(moved.sequence.0 + 1);
            case(
                "sequence",
                TopologyEventBody::MergeVerificationInterrupted { data: moved },
            );
        }
        TopologyEventBody::MergePrepared { data } => {
            let mut moved = data.clone();
            moved.expected_head = sha("a-head-nobody-read");
            case(
                "expected_head",
                TopologyEventBody::MergePrepared { data: moved },
            );
            let mut moved = data.clone();
            moved.candidate_ref = git_ref("candidates/decoy");
            case(
                "candidate_ref",
                TopologyEventBody::MergePrepared { data: moved },
            );
        }
        TopologyEventBody::MergeRejected { data } => {
            let mut moved = data.clone();
            moved.sequence = SequenceId(moved.sequence.0 + 1);
            case("sequence", TopologyEventBody::MergeRejected { data: moved });
            let mut moved = data.clone();
            moved.candidate.commit_sha = sha("a-commit-nobody-prepared");
            case(
                "candidate.commit_sha",
                TopologyEventBody::MergeRejected { data: moved },
            );
        }
        TopologyEventBody::TaskMerged { data } => {
            let mut moved = data.clone();
            moved.merged_sha = sha("a-sha-nobody-authorized");
            case("merged_sha", TopologyEventBody::TaskMerged { data: moved });
            let mut moved = data.clone();
            moved.sequence = SequenceId(moved.sequence.0 + 1);
            case("sequence", TopologyEventBody::TaskMerged { data: moved });
        }
        TopologyEventBody::QuestionRaised { data } => {
            let mut moved = data.clone();
            moved.question.key = TaskKey(9);
            case(
                "question.key",
                TopologyEventBody::QuestionRaised { data: moved },
            );
            let mut moved = data.clone();
            moved.question.options.clear();
            case(
                "question.options",
                TopologyEventBody::QuestionRaised { data: moved },
            );
        }
        TopologyEventBody::QuestionAnswered { data } => {
            let mut moved = data.clone();
            moved.question = QuestionId::from("q-this-log-never-asked");
            if let Answer4::Answered {
                binding_override, ..
            } = &mut moved.answer
            {
                if let Some(binding) = binding_override.as_mut() {
                    binding.question = QuestionId::from("q-this-log-never-asked");
                }
            }
            case(
                "question",
                TopologyEventBody::QuestionAnswered { data: moved },
            );
        }
        TopologyEventBody::BudgetExceeded { data } => {
            let mut moved = data.clone();
            moved.epoch = Epoch(moved.epoch.0 + 1);
            case("epoch", TopologyEventBody::BudgetExceeded { data: moved });
        }
        TopologyEventBody::RunFinished { data } => {
            let mut moved = data.clone();
            moved.outcome = match moved.outcome {
                RunOutcome::Complete => RunOutcome::Halted,
                _ => RunOutcome::Complete,
            };
            case("outcome", TopologyEventBody::RunFinished { data: moved });
        }
        TopologyEventBody::MergeVerificationCharged { data } => {
            let mut moved = data.clone();
            moved.sequence = SequenceId(moved.sequence.0 + 1);
            case(
                "sequence",
                TopologyEventBody::MergeVerificationCharged { data: moved },
            );
            let mut moved = data.clone();
            moved.reviews.clear();
            case(
                "reviews",
                TopologyEventBody::MergeVerificationCharged { data: moved },
            );
        }
        TopologyEventBody::PlanAmended { data } => {
            let mut moved = data.clone();
            moved.amendment = AmendmentId(String::new());
            case("amendment", TopologyEventBody::PlanAmended { data: moved });
            let mut moved = data.clone();
            moved.ops.clear();
            case("ops", TopologyEventBody::PlanAmended { data: moved });
            let mut moved = data.clone();
            for op in &mut moved.ops {
                let AmendOp::EditSpec { key, .. } = op;
                *key = TaskKey(9);
            }
            case("ops.key", TopologyEventBody::PlanAmended { data: moved });
        }
        TopologyEventBody::AttemptCharged { data } => {
            let mut moved = data.clone();
            moved.attempt = AttemptNumber(moved.attempt.0 + 1);
            case("attempt", TopologyEventBody::AttemptCharged { data: moved });
            let mut moved = data.clone();
            moved.cost_usd = None;
            moved.reviews.clear();
            case(
                "cost_usd+reviews",
                TopologyEventBody::AttemptCharged { data: moved },
            );
        }
        TopologyEventBody::CapacitySnapshot { .. }
        | TopologyEventBody::PoolExhausted { .. }
        | TopologyEventBody::DesignDefect { .. } => {}
    }
    out
}

pub(super) fn run_every_guarded_event_is_refused_the_same_way_live_and_on_a_hostile_replay() {
    let mut covered: BTreeSet<&'static str> = BTreeSet::new();
    let mut cases = 0_u32;
    for trace in [long_trace(), settled_trace(), finished_trace()] {
        for index in 0..trace.len() {
            let kind = trace[index].body.kind();
            let variants = one_field_invalid(&trace[index]);
            if variants.is_empty() {
                continue;
            }
            let prefix = TopologyFold::replay(inputs(), &trace[..index])
                .unwrap_or_else(|error| panic!("the prefix before {kind} replays: {error}"));
            for (label, invalid) in variants {
                let live_error = prefix
                    .plan_transition(&invalid)
                    .err()
                    .unwrap_or_else(|| panic!("{label} is not an invalid transition"));

                let mut hostile = trace[..index].to_vec();
                hostile.push(invalid);
                hostile.extend_from_slice(&trace[index + 1..]);
                assert!(
                    hostile.len() == trace.len()
                        && hostile
                            .iter()
                            .zip(&trace)
                            .filter(|(written, original)| written != original)
                            .count()
                            == 1,
                    "{label}: the hostile log is not the trace with exactly one line replaced, \
                     so the perturbation is not a perturbation"
                );
                let parsed =
                    TopologyFold::parse_log(&wire(&hostile)).expect("the hostile log parses");
                let replay_error = TopologyFold::replay(inputs(), &parsed)
                    .err()
                    .unwrap_or_else(|| {
                        panic!("{label}: a hostile log replayed to a state instead of refusing")
                    });
                assert_eq!(
                    replay_error, live_error,
                    "{label}: replay and live disagree about the same event over the same \
                         prefix"
                );
            }
            covered.insert(kind);
            cases += 1;
        }
    }

    let unguarded: BTreeSet<&'static str> = [
        "defer_wait_elapsed",
        "capacity_snapshot",
        "pool_exhausted",
        "design_defect",
    ]
    .into_iter()
    .collect();
    let expected: BTreeSet<&'static str> = TOPOLOGY_EVENT_KINDS
        .iter()
        .copied()
        .filter(|kind| !unguarded.contains(kind))
        .collect();
    assert_eq!(
        covered, expected,
        "a guarded kind was never swept for a hostile replay"
    );
    assert!(cases > 20, "the sweep was not vacuous: {cases}");

    let mut live = started();
    let mut trace = vec![run_started_event()];
    push(&mut live, &mut trace, budget_exceeded(0, Some(ZETA)));
    let elapsed = ev(TopologyEventBody::DeferWaitElapsed {
        data: DeferWaitElapsed4 {
            waited_ms: 30_000,
            round: 1,
        },
    });
    let live_error = refuse(&live, &elapsed);
    let mut hostile = trace.clone();
    hostile.push(elapsed);
    hostile.push(resume(container_runner()));
    let parsed = TopologyFold::parse_log(&wire(&hostile)).expect("the hostile log parses");
    assert_eq!(
        TopologyFold::replay(inputs(), &parsed)
            .expect_err("a wait that elapsed under a budget stop is refused on replay"),
        live_error
    );
}
