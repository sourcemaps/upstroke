use super::*;

#[test]
fn every_close_reason_is_distinguishable_including_each_run_ending_outcome() {
    let reasons = [
        GenerationCloseReason::ResumeDiscardsRetainedSession,
        GenerationCloseReason::WorktreeMissing,
        GenerationCloseReason::RunEnding {
            outcome: RunOutcome::Complete,
        },
        GenerationCloseReason::RunEnding {
            outcome: RunOutcome::Parked,
        },
        GenerationCloseReason::RunEnding {
            outcome: RunOutcome::Halted,
        },
        GenerationCloseReason::RunEnding {
            outcome: RunOutcome::BudgetExceeded,
        },
    ];
    let tags = [
        r#""reason":"resume_discards_retained_session""#,
        r#""reason":"worktree_missing""#,
        r#""reason":"run_ending","outcome":"complete""#,
        r#""reason":"run_ending","outcome":"parked""#,
        r#""reason":"run_ending","outcome":"halted""#,
        r#""reason":"run_ending","outcome":"budget_exceeded""#,
    ];
    let mut rendered = Vec::new();
    for (reason, tag) in reasons.iter().zip(tags) {
        let json = serde_json::to_string(reason).expect("serialize");
        assert_eq!(
            &serde_json::from_str::<GenerationCloseReason>(&json).expect("deserialize"),
            reason
        );
        assert!(json.contains(tag), "{json} does not carry {tag}");
        rendered.push(json);
    }
    let before = rendered.len();
    rendered.sort();
    rendered.dedup();
    assert_eq!(
        rendered.len(),
        before,
        "two close reasons serialize identically — a run-end closure would be \
         indistinguishable from another outcome's"
    );
    assert!(rendered.iter().any(|json| json.contains("budget_exceeded")));
}

#[test]
fn the_task_and_sequence_are_recoverable_from_every_event_that_has_one() {
    let expected_keys: Vec<Option<u32>> = vec![
        None,
        None,
        Some(9),
        Some(5),
        Some(5),
        Some(5),
        Some(7),
        Some(6),
        None,
        Some(2),
        Some(2),
        Some(2),
        None,
        None,
        Some(2),
        Some(2),
        None,
        Some(3),
        Some(3),
        Some(4),
        None,
        None,
        None,
        None,
        None,
        None,
        Some(5),
    ];
    let expected_sequences: Vec<Option<u32>> = vec![
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        Some(6),
        Some(6),
        Some(6),
        Some(6),
        Some(8),
        Some(6),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        Some(6),
        None,
        None,
    ];
    assert_eq!(expected_keys.len(), TOPOLOGY_EVENT_KINDS.len());
    assert_eq!(expected_sequences.len(), TOPOLOGY_EVENT_KINDS.len());

    for ((body, key), sequence) in every_kind()
        .iter()
        .zip(&expected_keys)
        .zip(&expected_sequences)
    {
        assert_eq!(body.key(), key.map(TaskKey), "{} key", body.kind());
        assert_eq!(
            body.sequence(),
            sequence.map(SequenceId),
            "{} sequence",
            body.kind()
        );
    }

    assert_ne!(expected_keys[2], expected_keys[3]);
    assert_ne!(expected_sequences[14], expected_sequences[15]);
}

#[test]
fn a_binding_is_compared_against_both_authorities_field_by_field() {
    let rung = FrozenRung {
        tier: Tier::Mid,
        agent: "codex".to_owned(),
        model: "gpt-5.6-sol".to_owned(),
        pinned: true,
    };
    let effort = Effort::XHigh;
    let frozen = RungBinding::from_frozen(&rung, effort);
    assert!(frozen.matches_frozen(&rung, effort));

    let movers: Vec<NamedBindingMove> = vec![
        ("tier", |b| b.tier = Tier::Frontier),
        ("agent", |b| b.agent = "claude-code".to_owned()),
        ("model", |b| b.model = "gpt-5.6".to_owned()),
        ("pinned", |b| b.pinned = false),
        ("effort", |b| b.effort = Effort::Low),
    ];
    for (name, move_field) in movers {
        let mut moved = frozen.clone();
        move_field(&mut moved);
        assert!(
            !moved.matches_frozen(&rung, effort),
            "moving {name} still matched the frozen rung"
        );
    }
    assert!(!frozen.matches_frozen(&rung, Effort::Low));

    for pinned in [true, false] {
        let authority = FrozenRung {
            tier: Tier::Mid,
            agent: "codex".to_owned(),
            model: "gpt-5.6-sol".to_owned(),
            pinned,
        };
        let recorded = RungBinding::from_frozen(&authority, effort);
        assert_eq!(recorded.pinned, pinned, "the pin was not carried");
        assert!(recorded.matches_frozen(&authority, effort));

        let other = FrozenRung {
            pinned: !pinned,
            ..authority.clone()
        };
        assert!(
            !recorded.matches_frozen(&other, effort),
            "a binding recorded against pinned={pinned} matched pinned={}",
            !pinned
        );
        assert_ne!(
            RungBinding::from_frozen(&authority, effort),
            RungBinding::from_frozen(&other, effort),
            "two packet-distinct frozen rungs produced the same binding"
        );
    }

    let binding = BindingOverride {
        key: task_key(3),
        question: QuestionId::from("q"),
        option_index: 1,
        agent: "codex".to_owned(),
        model: "gpt-5.6-sol".to_owned(),
        effort: Effort::XHigh,
    };
    let floor = Tier::Mid;
    let authorized = RungBinding::from_override(&binding, floor);
    assert_eq!(
        authorized,
        RungBinding {
            tier: floor,
            agent: "codex".to_owned(),
            model: "gpt-5.6-sol".to_owned(),
            pinned: true,
            effort: Effort::XHigh,
        },
        "errata E2: agent, model and effort come from the payload, the tier from the ladder's \
         frozen floor, and the pin from the fact that a human named it"
    );
    assert!(authorized.matches_override(&binding, floor));
    assert!(
        frozen.matches_override(&binding, floor),
        "the fixture's frozen rung is exactly the binding this override authorizes at mid"
    );
    for (name, move_field) in [
        (
            "agent",
            (|b: &mut RungBinding| b.agent = "aider".to_owned()) as fn(&mut RungBinding),
        ),
        ("model", |b: &mut RungBinding| b.model = "gpt-4".to_owned()),
        ("effort", |b: &mut RungBinding| b.effort = Effort::Medium),
        ("tier", |b: &mut RungBinding| b.tier = Tier::Frontier),
        ("pinned", |b: &mut RungBinding| b.pinned = false),
    ] {
        let mut moved = authorized.clone();
        move_field(&mut moved);
        assert!(
            !moved.matches_override(&binding, floor),
            "moving {name} still matched the override: E2 binds all five fields, and tier and \
             pin were the two the shipped half-rule left unbound"
        );
    }
    assert!(
        !authorized.matches_override(&binding, Tier::Frontier),
        "one payload authorizes different bindings on ladders with different floors"
    );
}

#[test]
fn a_topology_run_record_projects_to_the_registry_derivation_intact() {
    let plan = sample_plan();
    let started = run_started(&plan);
    let projected = started.registry_record();

    assert_eq!(projected.schema, TOPOLOGY_SCHEMA);
    assert_eq!(projected.run_id, started.run_id);
    assert_eq!(projected.base_sha, started.base_sha.0);
    assert_eq!(projected.plan_hash, started.plan_hash);
    assert_eq!(projected.chains, started.chains);
    assert_eq!(projected.effort_policy, Some(started.effort_policy));
    assert_eq!(projected.reviews.as_ref(), Some(&started.reviews));
    assert_eq!(projected.gate_cmds.as_ref(), Some(&started.gate_cmds));
    assert_eq!(
        projected.normalized_plan_digest.as_deref(),
        Some(started.normalized_plan_digest.as_str())
    );
    assert_eq!(projected.private_dir, started.private_dir);
    assert_eq!(projected.plan_path, started.plan_path);
    assert_eq!(projected.config_path, started.config_path);
    assert_eq!(projected.branch, started.branch);
    assert_eq!(projected.gates, started.gates);
    assert_eq!(projected.gates_from_config, started.gates_from_config);
    assert_eq!(projected.interaction_mode, started.interaction_mode);
    assert_eq!(projected.upstroke_version, started.upstroke_version);

    let registry = TaskRegistry::originals(&plan, &projected).expect("registry derives");
    assert_eq!(registry.len(), plan.tasks.len());
    let mut elsewhere = run_started(&plan);
    elsewhere.effort_policy = ResolvedEffortPolicy {
        small: Effort::Max,
        mid: Effort::Max,
        frontier: Effort::Max,
        review: Effort::Max,
    };
    let other =
        TaskRegistry::originals(&plan, &elsewhere.registry_record()).expect("registry derives");
    assert_ne!(registry.digest(), other.digest());
}

#[test]
fn a_topology_run_record_leaves_nothing_the_registry_would_call_incomplete() {
    let plan = sample_plan();
    let projected = run_started(&plan).registry_record();
    assert!(projected.effort_policy.is_some());
    assert!(projected.reviews.is_some());
    assert!(projected.gate_cmds.is_some());
    assert!(projected.normalized_plan_digest.is_some());
    assert!(TaskRegistry::originals(&plan, &projected).is_ok());
}

#[test]
fn a_topology_run_started_says_it_is_one() {
    let plan = sample_plan();
    let started = run_started(&plan);
    assert!(started.is_topology_schema());
    assert_eq!(started.schema, 4);

    let mut legacy = run_started(&plan);
    legacy.schema = 3;
    assert!(!legacy.is_topology_schema());
}

struct AttributedDesignDefect {
    body: TopologyEventBody,
    payload: serde_json::Value,
    reads_as: EffectiveAttribution<'static>,
}

fn attributed_design_defects() -> Vec<AttributedDesignDefect> {
    let ts = "2026-08-17T03:04:05.678Z";
    let envelope = |data: serde_json::Value| serde_json::json!({"ts": ts, "event": "design_defect", "data": data});
    vec![
        AttributedDesignDefect {
            body: TopologyEventBody::DesignDefect {
                data: DesignDefect::discovered(
                    QuestionId::from("q-design-0002"),
                    "  the plan says nothing about Ünicode cursors  ".to_owned(),
                    "opaque cursors".to_owned(),
                ),
            },
            payload: envelope(serde_json::json!({
                "question": "q-design-0002",
                "context": "  the plan says nothing about Ünicode cursors  ",
                "answer": "opaque cursors",
                "attribution": "discovered_hole",
            })),
            reads_as: EffectiveAttribution::Discovered,
        },
        AttributedDesignDefect {
            body: TopologyEventBody::DesignDefect {
                data: DesignDefect::convicted(
                    QuestionId::from("q-design-0003"),
                    "  the plan contradicts itself about Ünicode paths  ".to_owned(),
                    "rescope".to_owned(),
                    "design checklist item 2: path encoding is settled before execution".to_owned(),
                )
                .expect("a cited conviction"),
            },
            payload: envelope(serde_json::json!({
                "question": "q-design-0003",
                "context": "  the plan contradicts itself about Ünicode paths  ",
                "answer": "rescope",
                "attribution": "design_defect",
                "citation": "design checklist item 2: path encoding is settled before execution",
            })),
            reads_as: EffectiveAttribution::Convicted {
                citation: "design checklist item 2: path encoding is settled before execution",
            },
        },
    ]
}

#[test]
fn an_attributed_design_defect_serializes_to_its_independently_written_payload() {
    for fixture in attributed_design_defects() {
        assert_eq!(
            payload_of(&fixture.body),
            fixture.payload,
            "{:?} does not serialize to its independently written payload",
            fixture.reads_as
        );
    }
}

#[test]
fn an_attributed_design_defect_reads_through_the_informational_path() {
    let question_answered = every_kind()
        .iter()
        .zip(canonical_events())
        .find(|(body, _)| body.kind() == "question_answered")
        .map(|(_, canonical)| canonical)
        .expect("the corpus has a question_answered payload");
    assert_eq!(TOPOLOGY_EVENT_KINDS.len(), 27);
    assert_eq!(TOPOLOGY_TRANSACTION_KINDS, 24);

    for fixture in attributed_design_defects() {
        let decoded: TopologyEvent = serde_json::from_value(fixture.payload.clone())
            .unwrap_or_else(|error| panic!("{error} in {}", fixture.payload));
        assert_eq!(decoded.body, fixture.body);
        assert_eq!(decoded.body.kind(), "design_defect");
        assert!(
            !decoded.body.is_transaction(),
            "the attribution rides an informational record"
        );
        let TopologyEventBody::DesignDefect { data } = &decoded.body else {
            panic!("not a design_defect: {}", decoded.body.kind());
        };
        assert_eq!(data.effective_attribution(), fixture.reads_as);

        let mut widened = fixture.payload.clone();
        widened["data"]["Ünknown Column  "] = serde_json::Value::from("injected");
        let decoded: TopologyEvent = serde_json::from_value(widened)
            .expect("an informational record with an extra column costs nothing to ignore");
        assert_eq!(
            decoded.body, fixture.body,
            "the column is ignored, not kept"
        );

        let mut transaction = question_answered.clone();
        transaction["data"]["Ünknown Column  "] = serde_json::Value::from("injected");
        let refused = serde_json::from_value::<TopologyEvent>(transaction)
            .expect_err("the same column on a transaction is refused");
        assert!(
            refused
                .to_string()
                .starts_with("unknown field `Ünknown Column  `"),
            "{refused}"
        );
    }
}

#[test]
fn every_event_serializes_to_exactly_its_independently_written_payload() {
    let events = every_kind();
    let canonical = canonical_events();
    assert_eq!(
        canonical.len(),
        TOPOLOGY_EVENT_KINDS.len(),
        "the canonical corpus does not cover the whole vocabulary"
    );
    let pre_taxonomy = canonical
        .iter()
        .find(|value| value["event"] == "design_defect")
        .expect("the corpus has a design_defect payload");
    assert_eq!(
        pre_taxonomy["data"],
        serde_json::json!({
            "question": "q-design-0001",
            "context": "  the plan contradicts itself about Ünicode paths  ",
            "answer": "rescope"
        }),
        "the canonical design_defect keeps its pre-taxonomy three-field payload"
    );
    for (body, expected) in events.iter().zip(&canonical) {
        assert_eq!(
            &payload_of(body),
            expected,
            "{} does not serialize to its frozen payload",
            body.kind()
        );
    }
}

#[test]
fn every_event_decodes_from_its_independently_written_payload() {
    for (body, canonical) in every_kind().iter().zip(canonical_events()) {
        let decoded: TopologyEvent = serde_json::from_value(canonical.clone())
            .unwrap_or_else(|error| panic!("{}: {error} in {canonical}", body.kind()));
        assert_eq!(&decoded.body, body, "{}", body.kind());
        assert_eq!(decoded.ts, "2026-08-17T03:04:05.678Z");
    }
}

#[test]
fn every_nested_variant_is_pinned_to_its_frozen_tag_and_fields() {
    let paths = PathSet::Prefixes {
        paths: vec![crate::topology::paths::GitPath::from("src/a.rs")],
    };
    let paths_json = serde_json::json!({"region": "prefixes", "paths": ["src/a.rs"]});
    let question = frozen_question("q-1", task_key(3));
    let question_json = canonical_question("q-1", 3);

    pinned(&RunnerKind::Host, serde_json::json!("host"));
    pinned(&RunnerKind::Container, serde_json::json!("container"));
    pinned(&RunnerContract::HostV1, serde_json::json!("host-v1"));
    pinned(
        &RunnerContract::ContainerV1,
        serde_json::json!("container-v1"),
    );
    pinned(
        &host_runner(),
        serde_json::json!({
            "kind": "host",
            "policy": "host-v1",
            "image": null,
            "credential_volumes": null,
        }),
    );

    pinned(
        &SpawnAdmission::Runnable,
        serde_json::json!({"admission": "runnable"}),
    );
    pinned(
        &SpawnAdmission::HumanRequired {
            limit: 2,
            question: question.clone(),
        },
        serde_json::json!({
            "admission": "human_required",
            "limit": 2,
            "question": question_json.clone(),
        }),
    );
    pinned(
        &SpawnAdmission::HumanBinding {
            options: vec!["codex".to_owned()],
            question: question.clone(),
        },
        serde_json::json!({
            "admission": "human_binding",
            "options": ["codex"],
            "question": question_json.clone(),
        }),
    );

    pinned(
        &LeaseGrant::Predicted {
            paths: paths.clone(),
        },
        serde_json::json!({"lease": "predicted", "paths": paths_json.clone()}),
    );
    pinned(
        &LeaseGrant::InheritedLineage { root: task_key(7) },
        serde_json::json!({"lease": "inherited_lineage", "root": 7}),
    );

    pinned(
        &SettlementTransition::Succeeded,
        serde_json::json!({"transition": "succeeded"}),
    );
    pinned(
        &SettlementTransition::Retry,
        serde_json::json!({"transition": "retry"}),
    );
    pinned(
        &SettlementTransition::Escalated { rung: 2 },
        serde_json::json!({"transition": "escalated", "rung": 2}),
    );
    pinned(
        &SettlementTransition::Deferred {
            defers: 1,
            reason: "  rate limited  ".to_owned(),
        },
        serde_json::json!({
            "transition": "deferred",
            "defers": 1,
            "reason": "  rate limited  ",
        }),
    );
    pinned(
        &SettlementTransition::Parked {
            question: question.clone(),
        },
        serde_json::json!({"transition": "parked", "question": question_json.clone()}),
    );
    pinned(
        &SettlementTransition::Failed {
            halts_run: true,
            reason: "  ladder exhausted  ".to_owned(),
        },
        serde_json::json!({
            "transition": "failed",
            "halts_run": true,
            "reason": "  ladder exhausted  ",
        }),
    );

    pinned(
        &AttemptSettlement::Retained {
            retained_session: SessionId("s-1".to_owned()),
            retained_incarnation: Epoch(5),
        },
        serde_json::json!({
            "settlement": "retained",
            "retained_session": "s-1",
            "retained_incarnation": 5,
        }),
    );
    pinned(
        &AttemptSettlement::Closed {
            transition: SettlementTransition::Retry,
            lease: LeaseDisposition::PredictedRetained,
        },
        serde_json::json!({
            "settlement": "closed",
            "transition": {"transition": "retry"},
            "lease": "predicted_retained",
        }),
    );
    pinned(
        &LeaseDisposition::PredictedReleased,
        serde_json::json!("predicted_released"),
    );
    pinned(
        &LeaseDisposition::PredictedRetained,
        serde_json::json!("predicted_retained"),
    );
    pinned(
        &LeaseDisposition::LineageHeld,
        serde_json::json!("lineage_held"),
    );

    pinned(&Materialization::Clean, serde_json::json!("clean"));
    pinned(&Materialization::Conflict, serde_json::json!("conflict"));
    pinned(&Materialization::Empty, serde_json::json!("empty"));
    pinned(&Materialization::Retained, serde_json::json!("retained"));

    pinned(
        &GenerationCloseReason::ResumeDiscardsRetainedSession,
        serde_json::json!({"reason": "resume_discards_retained_session"}),
    );
    pinned(
        &GenerationCloseReason::WorktreeMissing,
        serde_json::json!({"reason": "worktree_missing"}),
    );
    pinned(
        &GenerationCloseReason::RunEnding {
            outcome: RunOutcome::BudgetExceeded,
        },
        serde_json::json!({"reason": "run_ending", "outcome": "budget_exceeded"}),
    );

    pinned(
        &CandidateLeaseEffect::ReplacesPredicted {
            paths: paths.clone(),
        },
        serde_json::json!({"lease_effect": "replaces_predicted", "paths": paths_json.clone()}),
    );
    pinned(
        &CandidateLeaseEffect::WidensLineage {
            root: task_key(1),
            paths: paths.clone(),
        },
        serde_json::json!({
            "lease_effect": "widens_lineage",
            "root": 1,
            "paths": paths_json.clone(),
        }),
    );
    pinned(
        &RejectionLeaseEffect::CreatesLineage {
            root: task_key(1),
            paths: paths.clone(),
        },
        serde_json::json!({
            "lease_effect": "creates_lineage",
            "root": 1,
            "paths": paths_json.clone(),
        }),
    );
    pinned(
        &RejectionLeaseEffect::WidensLineage {
            root: task_key(1),
            paths: paths.clone(),
        },
        serde_json::json!({
            "lease_effect": "widens_lineage",
            "root": 1,
            "paths": paths_json.clone(),
        }),
    );

    pinned(
        &VerificationBasis::StaleClean {
            prepared_ref: GitRef::from("refs/prepared/1"),
        },
        serde_json::json!({"basis": "stale_clean", "prepared_ref": "refs/prepared/1"}),
    );
    pinned(
        &VerificationBasis::AlreadyPresent,
        serde_json::json!({"basis": "already_present"}),
    );
    pinned(
        &VerificationSource::CandidatePrepared {
            key: task_key(2),
            generation: GenerationId(4),
        },
        serde_json::json!({"source": "candidate_prepared", "key": 2, "generation": 4}),
    );
    pinned(
        &VerificationSource::Verification {
            sequence: SequenceId(6),
        },
        serde_json::json!({"source": "verification", "sequence": 6}),
    );
    pinned(&VerificationVerdict::Passed, serde_json::json!("passed"));
    pinned(
        &VerificationVerdict::GatesFailed,
        serde_json::json!("gates_failed"),
    );
    pinned(
        &VerificationVerdict::Rejected,
        serde_json::json!("rejected"),
    );
    pinned(
        &RejectionDisposition::Conflict {
            paths: paths.clone(),
        },
        serde_json::json!({"disposition": "conflict", "paths": paths_json.clone()}),
    );
    pinned(&PreparedDisposition::Fast, serde_json::json!("fast"));
    pinned(
        &PreparedDisposition::StaleClean,
        serde_json::json!("stale_clean"),
    );
    pinned(
        &PreparedDisposition::AlreadyPresent,
        serde_json::json!("already_present"),
    );

    pinned(
        &UnavailableCause::HumanRequired {
            verdict: "  a licence question  ".to_owned(),
        },
        serde_json::json!({"cause": "human_required", "verdict": "  a licence question  "}),
    );
    for (kind, tag) in [
        (InfrastructureKind::RateLimited, "rate_limited"),
        (InfrastructureKind::ReviewUnavailable, "review_unavailable"),
        (InfrastructureKind::ReviewerTimeout, "reviewer_timeout"),
        (
            InfrastructureKind::RunnerSpawnFailure,
            "runner_spawn_failure",
        ),
    ] {
        pinned(&kind, serde_json::json!({"kind": tag}));
    }
    pinned(
        &InfrastructureKind::Other {
            detail: "  503  ".to_owned(),
        },
        serde_json::json!({"kind": "other", "detail": "  503  "}),
    );
    pinned(
        &UnavailableOutcome::Deferred { defers: 3 },
        serde_json::json!({"outcome": "deferred", "defers": 3}),
    );
    pinned(
        &UnavailableOutcome::Parked {
            question: question.clone(),
        },
        serde_json::json!({"outcome": "parked", "question": question_json.clone()}),
    );

    pinned(
        &MergeLeaseRelease::Candidate {
            key: task_key(2),
            generation: GenerationId(4),
        },
        serde_json::json!({"release": "candidate", "key": 2, "generation": 4}),
    );
    pinned(
        &MergeLeaseRelease::Lineage { root: task_key(0) },
        serde_json::json!({"release": "lineage", "root": 0}),
    );

    pinned(
        &Answer4::Answered {
            option_index: 1,
            binding_override: None,
        },
        serde_json::json!({
            "answer": "answered",
            "option_index": 1,
            "binding_override": null,
        }),
    );
    pinned(
        &Answer4::Declined {
            decline_halts_run: true,
        },
        serde_json::json!({"answer": "declined", "decline_halts_run": true}),
    );
    pinned(
        &BindingOverride {
            key: task_key(8),
            question: QuestionId::from("q-1"),
            option_index: 0,
            agent: "codex".to_owned(),
            model: "gpt-5.6-sol".to_owned(),
            effort: Effort::Low,
        },
        serde_json::json!({
            "key": 8,
            "question": "q-1",
            "option_index": 0,
            "agent": "codex",
            "model": "gpt-5.6-sol",
            "effort": "low",
        }),
    );

    pinned(
        &TopologyLimits {
            max_parallel: 7,
            max_defers: 3,
            max_merge_repairs: 5,
        },
        serde_json::json!({"max_parallel": 7, "max_defers": 3, "max_merge_repairs": 5}),
    );
    pinned(
        &PathSet::RepoWide,
        serde_json::json!({"region": "repo_wide"}),
    );
    pinned(&paths, paths_json);
}

#[test]
fn budget_exceeded_carries_the_epoch_its_stop_belongs_to() {
    let event = BudgetExceeded4 {
        epoch: Epoch(2),
        budget: BudgetKind::Run,
        limit_usd: 50.0,
        spent_usd: 51.25,
        key: Some(task_key(4)),
    };
    assert_eq!(
        event.stop(),
        BudgetStop {
            epoch: Epoch(2),
            budget: BudgetKind::Run,
        }
    );
    let mut later = event.clone();
    later.epoch = Epoch(3);
    assert_ne!(later.stop(), event.stop());
    let mut other_ceiling = event;
    other_ceiling.budget = BudgetKind::Task;
    assert_ne!(other_ceiling.stop().budget, BudgetKind::Run);
}

#[test]
fn a_plan_amended_record_requires_every_field() {
    fn object<'a>(
        payload: &'a mut serde_json::Value,
        pointer: &str,
    ) -> &'a mut serde_json::Map<String, serde_json::Value> {
        payload
            .pointer_mut(pointer)
            .and_then(serde_json::Value::as_object_mut)
            .expect("the canonical payload holds an object at this pointer")
    }

    fn refused(payload: serde_json::Value, what: &str) {
        assert!(
            serde_json::from_value::<PlanAmended>(payload.clone()).is_err(),
            "{what} was admitted: {payload}"
        );
    }

    let canonical = serde_json::json!({
        "amendment": "amend-0001",
        "author": {"author": "human", "via": "terminal"},
        "basis": "the task named the wrong module",
        "ops": [{
            "op": "edit_spec",
            "key": 3,
            "title": "Parse the amended payload",
            "body": "Add the payload types\nand their parse test.",
            "acceptance": ["every field is required", "an unknown field is refused"],
            "path_hints": ["events"],
        }],
    });
    let expected = PlanAmended {
        amendment: AmendmentId("amend-0001".to_owned()),
        author: AmendmentAuthor::Human {
            via: "terminal".to_owned(),
        },
        basis: "the task named the wrong module".to_owned(),
        ops: vec![AmendOp::EditSpec {
            key: task_key(3),
            title: "Parse the amended payload".to_owned(),
            body: "Add the payload types\nand their parse test.".to_owned(),
            acceptance: vec![
                "every field is required".to_owned(),
                "an unknown field is refused".to_owned(),
            ],
            path_hints: vec!["events".to_owned()],
        }],
    };
    assert_eq!(
        serde_json::from_value::<PlanAmended>(canonical.clone())
            .expect("the canonical payload parses"),
        expected
    );
    assert_eq!(
        serde_json::to_value(&expected).expect("the payload serializes"),
        canonical
    );

    let objects: [(&str, &[&str]); 3] = [
        ("", &["amendment", "author", "basis", "ops"]),
        ("/author", &["author", "via"]),
        (
            "/ops/0",
            &["op", "key", "title", "body", "acceptance", "path_hints"],
        ),
    ];
    for (pointer, keys) in objects {
        let mut whole = canonical.clone();
        assert_eq!(object(&mut whole, pointer).len(), keys.len());
        for key in keys {
            let mut payload = canonical.clone();
            let removed = object(&mut payload, pointer).remove(*key);
            assert!(removed.is_some());
            refused(payload, &format!("`{key}` missing at `{pointer}`"));
        }
        let mut payload = canonical.clone();
        let extended = object(&mut payload, pointer);
        let displaced = extended.insert("extra".to_owned(), true.into());
        assert!(displaced.is_none());
        refused(payload, &format!("an unknown key at `{pointer}`"));
    }

    let tags = [
        ("/author", "author", serde_json::json!("agent")),
        ("/ops/0", "op", serde_json::json!("add_task")),
    ];
    for (pointer, tag, unknown) in tags {
        let mut payload = canonical.clone();
        let displaced = object(&mut payload, pointer).insert(tag.to_owned(), unknown);
        assert!(displaced.is_some());
        refused(payload, &format!("the `{tag}` tag at `{pointer}`"));
    }
}
