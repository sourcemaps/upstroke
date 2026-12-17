use super::*;

#[test]
fn an_append_failure_at_merge_prepared_issues_no_cas_and_leaves_the_integration_ref() {
    let mut run = Run::started("append-fails-no-cas");
    let candidate = run.queue_candidate(ALPHA);
    let base = run.base();

    run.arm_point(
        EffectSiteId::Event(crate::topology::effects::EventSite::Append),
        crate::topology::effects::SubEffectPoint::Synced,
        crate::topology::effects::InjectionMode::ErrorReturn,
    );
    integrate_through(&mut run, &candidate)
        .expect_err("the merge_prepared append's sync was made to fail");

    assert!(
        !run.observed(
            EffectSiteId::Ref(RefSite::CompareAndSwapIntegration),
            HookPhase::Before
        ),
        "a failed merge_prepared append still reached the compare-and-swap"
    );
    assert_eq!(
        run.head().as_deref(),
        Some(base.as_str()),
        "the integration ref moved though the append failed"
    );
}

#[test]
fn fast_dual_holding_released_once() {
    let mut run = Run::started("fast-dual-holding");
    let candidate = run.queue_candidate(ALPHA);
    let request = IntegrationRequest::from_log(
        run.emitter.fold(),
        &run.emitter.durable_events(),
        &candidate,
    )
    .expect("request");
    let manager = run.fixture.manager.clone();

    run.reservations
        .take(ALPHA, ReservationKind::Integration)
        .expect("the provisional pair");
    assert_eq!(run.reservations.entitlements_held(), 2);
    assert_eq!(
        run.emitter.fold().pipeline_held(),
        0,
        "a queued candidate holds no fold-derived entitlement"
    );

    let decided = decide(&manager, &request).expect("the head reads");
    assert_eq!(decided.exact_base, ExactBase::Fast);
    let authorized = prepare_fast(&mut run, &request, decided.head).expect("merge_prepared(fast)");

    assert!(
        run.reservations.is_empty(),
        "the provisional pair converts at merge_prepared(fast)"
    );
    assert_eq!(run.emitter.fold().pipeline_held(), 1, "the pipeline half");
    assert!(run.emitter.fold().transaction().is_some(), "the merge half");
    assert!(!run.emitter.fold().pipeline_reservable());

    let published = publish(&mut run, &manager, authorized).expect("publish");
    assert_eq!(published.merged_sha, candidate.commit_sha);
    assert_eq!(run.emitter.fold().pipeline_held(), 0);
    assert!(run.emitter.fold().transaction().is_none());
    assert!(run.reservations.balances(), "taken once, converted once");
    run.replay_twice_equal();
}

#[test]
fn merge_prepared_fast_with_moved_head_or_wrong_proposed_or_pin_refused_live_and_on_replay() {
    let mut run = Run::started("fast-relations");
    let candidate = run.queue_candidate(ALPHA);
    let request = IntegrationRequest::from_log(
        run.emitter.fold(),
        &run.emitter.durable_events(),
        &candidate,
    )
    .expect("request");
    let sibling = run.queue_candidate(BETA);

    let honest = MergePrepared {
        sequence: request.sequence,
        disposition: PreparedDisposition::Fast,
        expected_head: run.base(),
        proposed_sha: candidate.commit_sha.clone(),
        key: ALPHA,
        generation: GenerationId(0),
        candidate_sha: candidate.commit_sha.clone(),
        candidate_ref: candidate.candidate_ref.clone(),
        prepared_ref: None,
        verification_source: VerificationSource::CandidatePrepared {
            key: ALPHA,
            generation: GenerationId(0),
        },
        verification: None,
        satisfies: vec![ALPHA],
    };
    let event = |prepared: MergePrepared| TopologyEvent {
        ts: "2026-09-06T12:00:00Z".to_owned(),
        body: TopologyEventBody::MergePrepared {
            data: Box::new(prepared),
        },
    };
    run.emitter
        .fold()
        .plan_transition(&event(honest.clone()))
        .expect("the honest fast publication is accepted, so the refusals below are its relations");

    let forged: Vec<(&str, MergePrepared)> = vec![
        (
            "a moved head",
            MergePrepared {
                expected_head: sibling.commit_sha.clone(),
                ..honest.clone()
            },
        ),
        (
            "a proposed commit that is not the candidate",
            MergePrepared {
                proposed_sha: sibling.commit_sha.clone(),
                candidate_sha: sibling.commit_sha.clone(),
                ..honest.clone()
            },
        ),
        (
            "a prepared pin",
            MergePrepared {
                prepared_ref: Some(prepared_pin_ref(
                    "01SCAFFOLD00000000000000AA",
                    SequenceId(0),
                )),
                ..honest.clone()
            },
        ),
    ];
    let log = run.emitter.durable_events();
    let inputs = crate::topology::fold::FrozenInputs {
        plan: crate::engine::topology::scaffold::plan(),
        normalized_plan_digest: crate::engine::topology::scaffold::NORMALIZED_DIGEST.to_owned(),
    };
    for (label, prepared) in forged {
        let forged = event(prepared);
        let live = run
            .emitter
            .fold()
            .plan_transition(&forged)
            .expect_err(label);
        let mut replayed = log.clone();
        replayed.push(forged);
        let on_replay = TopologyFold::replay(inputs.clone(), &replayed)
            .err()
            .unwrap_or_else(|| panic!("{label}: a replay of the log plus the forgery must refuse"));
        assert_eq!(
            live, on_replay,
            "{label}: live and replay refuse differently"
        );
    }
    assert_eq!(
        run.head().as_deref(),
        Some(run.base().as_str()),
        "nothing moved the ref"
    );
    assert!(
        !run.observed(
            EffectSiteId::Ref(RefSite::CompareAndSwapIntegration),
            HookPhase::Before
        ),
        "no CAS was issued for a refused authorization"
    );
}

#[test]
fn a_symbolic_or_checked_out_integration_ref_refuses_before_any_append() {
    let mut run = Run::started("publishable");
    let candidate = run.queue_candidate(ALPHA);
    let refname = run.integration_ref();
    let kinds_before = run.emitter.durable_kinds();

    let branch = refname
        .as_str()
        .strip_prefix("refs/heads/")
        .expect("the integration ref is a branch")
        .to_owned();
    let checkout = run.fixture.root.join("operator-checkout");
    git(
        &run.fixture.base,
        &[
            "worktree",
            "add",
            "--quiet",
            checkout.to_str().expect("utf-8 scratch path"),
            &branch,
        ],
    );
    let error = integrate_through(&mut run, &candidate).expect_err("a checked-out ref refuses");
    assert!(
        error.to_string().contains("checked out"),
        "the refusal names the cause: {error}"
    );
    assert_eq!(
        run.emitter.durable_kinds(),
        kinds_before,
        "nothing was appended"
    );
    assert!(run.reservations.is_empty(), "the reservation was cancelled");
    git(
        &run.fixture.base,
        &[
            "worktree",
            "remove",
            "--force",
            checkout.to_str().expect("utf-8 scratch path"),
        ],
    );

    git(
        &run.fixture.base,
        &["symbolic-ref", refname.as_str(), "refs/heads/elsewhere"],
    );
    let error = integrate_through(&mut run, &candidate).expect_err("a symbolic ref refuses");
    assert!(
        error.to_string().contains("symbolic"),
        "the refusal names the cause: {error}"
    );
    assert_eq!(
        run.emitter.durable_kinds(),
        kinds_before,
        "nothing was appended"
    );
    assert!(run.reservations.is_empty(), "the reservation was cancelled");
    assert!(
        !run.observed(
            EffectSiteId::Ref(RefSite::CompareAndSwapIntegration),
            HookPhase::Before
        ),
        "no CAS was issued"
    );
    assert_eq!(
        run.task_state(ALPHA),
        TaskState::AwaitingMerge,
        "the candidate stays queued"
    );
    assert!(run.reservations.balances());
}

#[test]
fn third_sha_refused_and_a_ref_already_at_the_proposal_only_records() {
    let mut run = Run::started("third-sha");
    let candidate = run.queue_candidate(ALPHA);
    let request = IntegrationRequest::from_log(
        run.emitter.fold(),
        &run.emitter.durable_events(),
        &candidate,
    )
    .expect("request");
    let manager = run.fixture.manager.clone();
    run.reservations
        .take(ALPHA, ReservationKind::Integration)
        .expect("reserve");
    let decided = decide(&manager, &request).expect("decide");
    let authorized = prepare_fast(&mut run, &request, decided.head).expect("prepared");
    let kinds_after_prepared = run.emitter.durable_kinds();

    let foreign = {
        let scratch = run.fixture.root.join("foreign");
        git(
            &run.fixture.base,
            &[
                "worktree",
                "add",
                "--quiet",
                "--detach",
                scratch.to_str().expect("utf-8 scratch path"),
                run.base().as_str(),
            ],
        );
        crate::workspace_manager::fixture::write_file(&scratch.join("foreign.txt"), b"foreign\n");
        git(&scratch, &["add", "-A"]);
        git(&scratch, &["commit", "-q", "-m", "foreign"]);
        let sha = git(&scratch, &["rev-parse", "HEAD"]);
        git(
            &run.fixture.base,
            &[
                "worktree",
                "remove",
                "--force",
                scratch.to_str().expect("utf-8 scratch path"),
            ],
        );
        sha
    };
    git(
        &run.fixture.base,
        &[
            "update-ref",
            "--no-deref",
            run.integration_ref().as_str(),
            &foreign,
            run.base().as_str(),
        ],
    );

    let error = publish(&mut run, &manager, authorized.clone()).expect_err("a third SHA refuses");
    assert!(
        error.to_string().contains("third SHA") && error.to_string().contains(&foreign),
        "the refusal names the foreign commit: {error}"
    );
    assert_eq!(
        run.emitter.durable_kinds(),
        kinds_after_prepared,
        "nothing was appended after the refusal"
    );
    assert_eq!(
        run.head().as_deref(),
        Some(foreign.as_str()),
        "the ref was not touched"
    );
    assert!(
        !run.observed(
            EffectSiteId::Ref(RefSite::CompareAndSwapIntegration),
            HookPhase::Before
        ),
        "no CAS was issued against a third SHA"
    );
    assert!(
        run.emitter.fold().transaction().is_some(),
        "the authorization is still owed: an authorized publication is never abandoned"
    );

    git(
        &run.fixture.base,
        &[
            "update-ref",
            "--no-deref",
            run.integration_ref().as_str(),
            candidate.commit_sha.as_str(),
            &foreign,
        ],
    );
    let published = publish(&mut run, &manager, authorized).expect("the record completes");
    assert_eq!(published.merged_sha, candidate.commit_sha);
    assert!(
        !run.observed(
            EffectSiteId::Ref(RefSite::CompareAndSwapIntegration),
            HookPhase::Before
        ),
        "a ref already at the proposal is not swapped again"
    );
    assert_eq!(run.task_state(ALPHA), TaskState::Merged);
    assert!(run.emitter.fold().transaction().is_none());
    run.replay_twice_equal();
}

#[test]
fn stale_candidate_takes_staging_path_and_publishes_pinned_proposal() {
    let mut run = Run::started("stale-clean");
    run.verify_gates.push(passing_gate());
    run.verify_reviewers.push(passing_reviewer());
    let first = run.queue_candidate(ALPHA);
    let second = run.queue_candidate(BETA);
    published(integrate_through(&mut run, &first).expect("alpha is exact-base"));
    let head_after_first = run.head().expect("the head moved");
    assert_ne!(
        head_after_first,
        run.base().0,
        "the head is no longer beta's base"
    );

    let terminal = integrate_through(&mut run, &second).expect("beta takes the staging path");
    let published = published(terminal);
    assert_eq!(published.key, BETA);
    assert_eq!(published.sequence, SequenceId(1));

    let proposal = run.head().expect("the head moved again");
    assert_ne!(
        proposal, second.commit_sha.0,
        "a stale merge does not publish the candidate itself"
    );
    assert_eq!(published.merged_sha.0, proposal);
    assert_eq!(
        git(&run.fixture.base, &["rev-parse", &format!("{proposal}^")]),
        head_after_first,
        "the proposal's parent is the head it was cherry-picked onto"
    );

    let prepared = merge_prepared_of_sequence(&run, SequenceId(1));
    assert_eq!(prepared.disposition, PreparedDisposition::StaleClean);
    assert_eq!(prepared.expected_head.0, head_after_first);
    assert_eq!(prepared.proposed_sha.0, proposal);
    assert!(
        prepared.prepared_ref.is_some(),
        "a stale_clean publication pins its proposal"
    );
    assert!(
        prepared
            .verification
            .as_ref()
            .is_some_and(crate::topology::events::VerificationRecord::passed)
    );

    assert!(
        run.fixture
            .manager
            .intents()
            .expect("intents")
            .iter()
            .all(|slot| !matches!(slot, crate::workspace_manager::Slot::Staging { .. })),
        "the staging intent survived the terminal"
    );
    assert!(
        run.fixture
            .manager
            .direct_ref_target(prepared.prepared_ref.as_ref().expect("a pin").as_str())
            .expect("read the pin")
            .is_none(),
        "the prepared pin survived task_merged"
    );
    assert!(
        run.observed(
            EffectSiteId::Object(ObjectSite::ProposalCherryPick),
            HookPhase::After
        ),
        "the proposal was never cherry-picked"
    );
    assert_eq!(
        gate_heads(&run),
        vec![proposal.clone()],
        "the gate ran on a snapshot whose HEAD is the proposal"
    );
    assert_ne!(proposal, second.commit_sha.0);
    let reviews = review_runs(&run);
    assert_eq!(
        reviews
            .iter()
            .map(|ran| ran.head_at_spawn.clone())
            .collect::<Vec<_>>(),
        vec![Some(proposal.clone())],
        "the reviewer ran on a snapshot whose HEAD is the proposal"
    );
    assert_eq!(
        reviews[0].workspace,
        review_snapshot_path(&run, 1, 0),
        "the reviewer's checkout is its own exact snapshot of the proposal"
    );
    assert_ne!(
        reviews[0].workspace,
        gate_workspace(&run),
        "the reviewer shared the gate's snapshot"
    );
    let staging_path = run.fixture.manager.slot_path(&staging_slot(SequenceId(1)));
    assert!(
        run.runner
            .ran()
            .iter()
            .all(|ran| ran.workspace != staging_path),
        "no process ran in the staging worktree"
    );
    assert_eq!(run.task_state(BETA), TaskState::Merged);
    assert!(run.reservations.balances());
    run.replay_twice_equal();
}

#[test]
fn a_recovered_authorization_is_the_live_one_and_completes_through_the_same_publish() {
    let mut run = Run::started("recovered-authorization");
    let candidate = run.queue_candidate(ALPHA);
    let request = IntegrationRequest::from_log(
        run.emitter.fold(),
        &run.emitter.durable_events(),
        &candidate,
    )
    .expect("request");
    let manager = run.fixture.manager.clone();

    assert_eq!(
        Authorized::from_fold(run.emitter.fold()).expect("read"),
        None,
        "nothing is authorized before merge_prepared"
    );

    run.reservations
        .take(ALPHA, ReservationKind::Integration)
        .expect("reserve");
    let decided = decide(&manager, &request).expect("decide");
    let live = prepare_fast(&mut run, &request, decided.head).expect("prepared");

    let recovered = Authorized::from_fold(run.emitter.fold())
        .expect("read")
        .expect("merge_prepared authorized a publication");
    assert_eq!(
        recovered, live,
        "what a resume derives from the fold's Prepared transaction is exactly what the live \
         sequence authorized: a fast publication with no pin and no staging"
    );
    assert_eq!(recovered.pin, None);
    assert_eq!(recovered.staging, None);

    let published = publish(&mut run, &manager, recovered).expect("publish");
    assert_eq!(published.merged_sha, candidate.commit_sha);
    assert_eq!(run.head().as_deref(), Some(candidate.commit_sha.as_str()));
    assert_eq!(
        Authorized::from_fold(run.emitter.fold()).expect("read"),
        None,
        "a completed publication authorizes nothing further"
    );
    run.replay_twice_equal();
}
