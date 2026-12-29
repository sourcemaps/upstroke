use super::*;

#[test]
fn attempt_started_is_durable_before_any_spawn() {
    let mut run = Run::started("o23");
    let dispatched = run.dispatch(ALPHA, 0);
    let plan = run.attempt_plan(ALPHA, 1);
    let mut process = Process::new();

    let mark = run.mark();
    let started = context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the attempt starts");

    assert_eq!(
        run.emitter.durable_kinds(),
        vec!["run_started", "task_dispatched", "attempt_started"],
        "O23: the attempt is durable"
    );
    let events = run.emitter.durable_events();
    let crate::topology::events::TopologyEventBody::AttemptStarted { data } = &events[2].body
    else {
        panic!("the third durable event is not an attempt");
    };
    assert_eq!(data.attempt, plan.attempt);
    assert_eq!(
        data.binding, plan.binding,
        "INV-19: the frozen rung binding"
    );
    assert!(
        data.resume_session.is_none() && data.materialization_observed.is_none(),
        "a fresh ordinary attempt resumes nothing and materializes nothing"
    );

    let ran = run.runner.ran();
    assert_eq!(ran.len(), 1, "one worker, and nothing else yet");
    assert_eq!(ran[0].invocation, started.identities.worker());
    assert_eq!(
        ran[0].workspace, dispatched.worktree,
        "the worker runs in the task worktree"
    );
    assert_eq!(
        ran[0].durable_at_spawn,
        vec!["run_started", "task_dispatched", "attempt_started"],
        "O23: `attempt_started` must already be on disk when the worker is asked for"
    );
    assert_eq!(
        run.count_after(mark, APPEND, HookPhase::After),
        1,
        "one append for the attempt, and it is the one the worker ran after"
    );

    assert_eq!(
        run.emitter.generation_class(ALPHA, GENERATION),
        GenerationClass::InFlight {
            attempt: plan.attempt
        }
    );
    assert!(
        process.balances(),
        "the worker's slot and registration settled"
    );
}

#[test]
fn a_reported_price_that_is_no_amount_is_kept_as_unknown_and_charges_nothing() {
    let attempt = crate::topology::events::AttemptNumber(2);
    let charge_of = |reported: Option<f64>| {
        let mut spend = AttemptSpend::default();
        spend.worker_reported(reported);
        spend.charge(ALPHA, GENERATION, attempt)
    };
    for unknown in [
        None,
        Some(f64::NAN),
        Some(f64::INFINITY),
        Some(f64::NEG_INFINITY),
        Some(-0.25),
    ] {
        assert_eq!(charge_of(unknown), None, "{unknown:?} is nothing to record");
    }
    for price in [0.0, 0.25] {
        assert_eq!(
            charge_of(Some(price)),
            Some(crate::topology::events::AttemptCharged {
                key: ALPHA,
                generation: GENERATION,
                attempt,
                cost_usd: Some(price),
                reviews: Vec::new(),
            }),
            "a price of {price} is charged to the attempt it was reported for"
        );
    }
}

fn pass(name: &str, cost_usd: Option<f64>) -> ReviewRecord {
    ReviewRecord {
        pass: name.to_owned(),
        agent: "reviewer".to_owned(),
        model: "review-model".to_owned(),
        adapter: None,
        preflight_cli_version: None,
        effort: None,
        pool: None,
        cost_usd,
        outcome: crate::events::ReviewPassOutcome::Passed,
    }
}

#[test]
fn a_pass_charged_so_far_is_replaced_by_its_next_charge() {
    let so_far = |cost_usd: Option<f64>| ReviewRecord {
        outcome: crate::events::ReviewPassOutcome::Unavailable,
        ..pass("second", cost_usd)
    };
    let mut spend = AttemptSpend::default();
    let charged = |spend: &AttemptSpend| {
        spend
            .charge(ALPHA, GENERATION, crate::topology::events::AttemptNumber(1))
            .expect("a pass is something to record")
            .reviews
    };

    spend.charge_so_far(&pass("first", Some(1.0)));
    ReviewAccount::charge(&mut spend, &pass("first", Some(2.5)));
    spend.charge_so_far(&so_far(Some(0.25)));
    assert_eq!(
        charged(&spend),
        vec![pass("first", Some(2.5)), so_far(Some(0.25))],
        "the running pass stands after the finished one, which it does not replace"
    );
    for unusable in [f64::NAN, f64::INFINITY, -0.25] {
        spend.charge_so_far(&so_far(Some(unusable)));
        assert_eq!(
            charged(&spend),
            vec![pass("first", Some(2.5)), so_far(None)],
            "{unusable} so far is kept as unknown, in place of the price before it"
        );
    }
    ReviewAccount::charge(&mut spend, &pass("second", Some(0.5)));
    assert_eq!(
        charged(&spend),
        vec![pass("first", Some(2.5)), pass("second", Some(0.5))],
        "the finished pass takes the place of what it had cost so far"
    );
    ReviewAccount::charge(&mut spend, &pass("third", None));
    assert_eq!(
        charged(&spend).len(),
        3,
        "a finished pass is not replaced by the next one"
    );
}

#[test]
fn the_passes_of_a_spend_are_charged_in_order_and_an_unusable_price_as_unknown() {
    let attempt = crate::topology::events::AttemptNumber(2);
    let mut spend = AttemptSpend::default();
    for (name, reported) in [
        ("first", Some(2.5)),
        ("second", Some(-2.5)),
        ("third", Some(f64::NAN)),
        ("fourth", Some(f64::INFINITY)),
        ("fifth", None),
        ("sixth", Some(0.0)),
    ] {
        ReviewAccount::charge(&mut spend, &pass(name, reported));
    }
    let of_passes = |cost_usd: Option<f64>| crate::topology::events::AttemptCharged {
        key: ALPHA,
        generation: GENERATION,
        attempt,
        cost_usd,
        reviews: vec![
            pass("first", Some(2.5)),
            pass("second", None),
            pass("third", None),
            pass("fourth", None),
            pass("fifth", None),
            pass("sixth", Some(0.0)),
        ],
    };
    assert_eq!(
        spend.charge(ALPHA, GENERATION, attempt),
        Some(of_passes(None)),
        "passes are something to record where the worker's price is unknown"
    );
    spend.worker_reported(Some(0.25));
    assert_eq!(
        spend.charge(ALPHA, GENERATION, attempt),
        Some(of_passes(Some(0.25))),
        "and they stand beside the worker's price where it is known"
    );
}

#[test]
fn every_process_of_an_attempt_is_recorded_reviewers_included() {
    let mut run = Run::started("ledger-covers-reviews");
    let dispatched = run.dispatch(ALPHA, 0);
    let plan = run.attempt_plan(ALPHA, 1);
    let mut process = Process::new();

    let expected = 1 + plan.gates.len() + plan.reviewers.len();
    assert!(
        plan.reviewers.len() >= 2,
        "this fixture plans {} reviewer(s); with none the count below would \
         pass without covering the case it exists for",
        plan.reviewers.len()
    );

    let started = context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("start");
    agent_edits(&dispatched.worktree);
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("capture");
    let review_inputs = run.review_inputs();
    let assessed = context!(run, process)
        .assess(
            dispatched.site(),
            &plan,
            &started,
            &capture,
            &review_inputs.diff,
            crate::ir::TaskKind::Implement,
        )
        .expect("the scaffold's adapter parses its own worker output");
    context!(run, process)
        .judge(
            dispatched.site(),
            &plan,
            Judging {
                run: &started,
                capture: &capture,
                assessed: &assessed,
            },
            &review_inputs,
            &|pass| crate::review::ReviewInvocations {
                pass: started.identities.review_pass(pass, 0),
                reask: started.identities.review_reask(pass, 0),
            },
        )
        .expect("judge");

    assert_eq!(
        process.ledger.completed(),
        expected,
        "the ledger holds {} settled invocation(s) for an attempt that ran one \
         worker, {} gate(s) and {} reviewer(s)",
        process.ledger.completed(),
        plan.gates.len(),
        plan.reviewers.len()
    );
    assert!(process.balances(), "and every one of them settled");
}

#[test]
fn a_completed_review_is_charged_before_its_processes_are_checked_against_the_grant() {
    const SEQUENCE: u32 = 1;

    let mut run = Run::started("charge-before-settle");
    let mut process = Process::new();
    let reviewers = vec![ReviewerPlan {
        agent: AgentId::new(crate::engine::topology::scaffold::REVIEW_AGENT),
        profile: crate::review::profile_for(
            crate::engine::topology::scaffold::REVIEW_AGENT,
            "review-model",
            "review",
            crate::ir::Effort::High,
        ),
        lens: review::Lens::Acceptance,
        preflight_cli_version: None,
        timeout: std::time::Duration::from_secs(120),
    }];
    let inputs = run.review_inputs();
    let identities = SequenceIdentities::new(crate::topology::events::SequenceId(SEQUENCE));
    let proposed = ObjectId::new(run.base().0).expect("the fixture's head commit is an object id");

    let reviews = CostedReview { cost_usd: 2.5 };
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::new();
    let mut account = SpendAccount::default();
    let error = Judge {
        manager: &run.fixture.manager,
        hooks: &mut run.hooks,
        runner: &run.runner,
        standing: Standing::of(run.emitter.fold(), &identities.gate(0, 0)),
        registrar: &std::sync::Mutex::new(&mut process.ledger),
        carried: &crate::engine::topology::preflight::Carried::default(),
        adapters: &adapters,
        paths: &run.paths,
        reviews: &reviews,
    }
    .judge(
        &Subject {
            snapshot: SnapshotOf::Commit {
                commit: proposed.clone(),
                onto: proposed,
            },
            disposal: SnapshotDisposal::AfterTheTerminal,
            names: JudgeNames::Integration {
                sequence: u64::from(SEQUENCE),
            },
            identities: JudgeIdentities::Sequence(identities),
            stem: format!("integration-s{SEQUENCE}"),
            gates: &[],
            reviewers: &reviewers,
            inputs: &inputs,
            prior_failure: None,
            invocations: &move |pass| review::ReviewInvocations {
                pass: identities.review_pass(pass, 0),
                reask: identities.review_reask(pass, 0),
            },
        },
        &mut account,
    )
    .expect_err("a pass reporting a process nothing registered is refused after it returned");

    assert!(
        matches!(
            &error,
            JudgeError::Other(UpstrokeError::Refused { message })
                if message.contains("ran through the slot pair it was handed")
        ),
        "the refusal is the grant check and not something before it: {error:?}"
    );
    assert_eq!(
        process.ledger.registered(),
        0,
        "the double ran nothing through the grant, which is the fault injected"
    );
    assert_eq!(
        account
            .passes()
            .iter()
            .map(|review| review.cost_usd)
            .collect::<Vec<_>>(),
        vec![Some(2.5)],
        "the pass that returned is charged, whatever the settlement after it does"
    );
    let mut spend = crate::engine::topology::select::Spend::new();
    spend.record_reviews(ALPHA, account.passes());
    assert!(
        (spend.run_total() - 2.5).abs() < 1e-9,
        "and the run total a ceiling reads carries it: {}",
        spend.run_total()
    );
}

#[test]
fn a_review_pass_registers_and_holds_its_pair_while_its_process_runs() {
    let mut run = Run::started("reviewer-holds-its-pair");
    let dispatched = run.dispatch(ALPHA, 0);
    let plan = run.attempt_plan(ALPHA, 1);
    let mut process = Process::new();
    let started = context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the worker runs and ends");
    assert!(
        process.balances(),
        "the worker's pair was released when its process ended"
    );

    let reviewers = vec![ReviewerPlan {
        agent: AgentId::new(crate::engine::topology::scaffold::REVIEW_AGENT),
        profile: crate::review::profile_for(
            crate::engine::topology::scaffold::REVIEW_AGENT,
            "review-model",
            "review",
            crate::ir::Effort::High,
        ),
        lens: review::Lens::Acceptance,
        preflight_cli_version: None,
        timeout: std::time::Duration::from_secs(120),
    }];
    let inputs = run.review_inputs();
    let proposed = ObjectId::new(run.base().0).expect("the fixture's head commit is an object id");
    let identities = started.identities;
    let contending = ContendingReview {
        recording: &run.runner,
        refusal: std::sync::Mutex::new(None),
    };
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::new();
    let judgement = Judge {
        manager: &run.fixture.manager,
        hooks: &mut run.hooks,
        runner: &run.runner,
        standing: Standing::of(run.emitter.fold(), &identities.worker()),
        registrar: &std::sync::Mutex::new(&mut process.ledger),
        carried: &crate::engine::topology::preflight::Carried::default(),
        adapters: &adapters,
        paths: &run.paths,
        reviews: &contending,
    }
    .judge(
        &Subject {
            snapshot: SnapshotOf::Commit {
                commit: proposed.clone(),
                onto: proposed,
            },
            disposal: SnapshotDisposal::AfterTheTerminal,
            names: JudgeNames::Attempt {
                key: dispatched.key.0,
                generation: dispatched.generation.0,
                attempt: plan.attempt.0,
            },
            identities: JudgeIdentities::Attempt(identities),
            stem: "reviewer-holds-its-pair".to_owned(),
            gates: &[],
            reviewers: &reviewers,
            inputs: &inputs,
            prior_failure: None,
            invocations: &move |pass| review::ReviewInvocations {
                pass: identities.review_pass(pass, 0),
                reask: identities.review_reask(pass, 0),
            },
        },
        &mut NoReviewAccount,
    )
    .expect("the pass is judged");
    assert!(judgement.failure.is_none() && judgement.reviews.len() == 1);

    let refusal = contending
        .refusal
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
        .expect("the double tried a second process of the reviewer's agent");
    assert!(
        refusal.contains(
            "The coordinator never blocks on an entitlement, provisional reservation, or slot"
        ),
        "the second process was refused its pair by the broker: {refusal}"
    );
    assert!(
        refusal.contains(&identities.review_pass(0, 0).render()),
        "and the holder it names is the running pass, so the pass was registered and granted \
         before its process started: {refusal}"
    );

    assert_eq!(
        (process.ledger.completed(), process.ledger.cancelled()),
        (2, 1),
        "the worker and the pass ran; the refused second process was withdrawn"
    );
    assert_eq!(
        (
            process.ledger.slots().granted(),
            process.ledger.slots().released()
        ),
        (2, 2),
        "the worker and the pass each took their pair and released it once"
    );
    assert!(process.balances());
    assert!(
        !run.runner
            .ran()
            .iter()
            .any(|ran| ran.invocation == identities.review_reask(0, 0)),
        "the refused process never reached the Runner"
    );
}

#[test]
fn a_refused_gate_ends_the_set_and_its_cause_survives() {
    let mut run = Run::started("gate-short-circuit");
    let dispatched = run.dispatch(ALPHA, 0);
    let mut plan = run.attempt_plan(ALPHA, 1);
    let second = plan.gates[0].clone();
    plan.gates.push(second);
    run.runner.set_codes(vec![0, 2, 127]);
    let mut process = Process::new();

    let started = context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("start");
    agent_edits(&dispatched.worktree);
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("capture");
    let review_inputs = run.review_inputs();
    let assessed = context!(run, process)
        .assess(
            dispatched.site(),
            &plan,
            &started,
            &capture,
            &review_inputs.diff,
            crate::ir::TaskKind::Implement,
        )
        .expect("the scaffold's adapter parses its own worker output");
    let judgement = context!(run, process)
        .judge(
            dispatched.site(),
            &plan,
            Judging {
                run: &started,
                capture: &capture,
                assessed: &assessed,
            },
            &review_inputs,
            &|pass| crate::review::ReviewInvocations {
                pass: started.identities.review_pass(pass, 0),
                reask: started.identities.review_reask(pass, 0),
            },
        )
        .expect("judge");

    assert_eq!(
        judgement.gates.len(),
        1,
        "the second gate ran after the first refused, so a rejected diff bought \
         a gate that could not change the verdict"
    );
    let failure = judgement
        .failure
        .as_ref()
        .expect("a refused gate fails the attempt");
    assert_eq!(
        failure.kind,
        crate::ladder::FailureKind::GateFailed,
        "the first cause did not survive: the attempt is recorded as {:?}, \
         which is what the SECOND gate would have produced",
        failure.kind
    );
    assert!(
        !judgement.accepted(),
        "an attempt whose gate refused was accepted"
    );

    assert_eq!(
        failure.feedback.as_deref().map(str::trim),
        Some(
            format!(
                "{} (exit 2)",
                crate::engine::topology::scaffold::GATE_DIAGNOSTIC
            )
            .as_str()
        ),
        "the gate's output did not reach the failure's feedback: {:?}",
        failure.feedback
    );
    assert!(
        failure.reason.contains("scaffold"),
        "the failure does not name the gate: {}",
        failure.reason
    );
}

#[test]
fn capture_precedes_the_snapshots_and_every_snapshot_commits_before_its_intent() {
    let mut run = Run::started("o25-27");
    let dispatched = run.dispatch(ALPHA, 0);
    let plan = run.attempt_plan(ALPHA, 1);
    let mut process = Process::new();

    let started = context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("start");
    agent_edits(&dispatched.worktree);
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("capture");
    let mark = run.mark();
    let review_inputs = run.review_inputs();
    let assessed = context!(run, process)
        .assess(
            dispatched.site(),
            &plan,
            &started,
            &capture,
            &review_inputs.diff,
            crate::ir::TaskKind::Implement,
        )
        .expect("the scaffold's adapter parses its own worker output");
    let judgement = context!(run, process)
        .judge(
            dispatched.site(),
            &plan,
            Judging {
                run: &started,
                capture: &capture,
                assessed: &assessed,
            },
            &review_inputs,
            &|pass| crate::review::ReviewInvocations {
                pass: started.identities.review_pass(pass, 0),
                reask: started.identities.review_reask(pass, 0),
            },
        )
        .expect("judge");

    let stage = run.must_order_of(STAGE, HookPhase::Before);
    let write_tree = run.must_order_of(WRITE_TREE, HookPhase::Before);
    let commit = run.must_order_of(SNAPSHOT_COMMIT, HookPhase::Before);
    assert!(
        stage < write_tree && write_tree < commit,
        "O25: capture (stage={stage}, write-tree={write_tree}) precedes the snapshots \
         (commit={commit})"
    );

    let snapshots = 1 + plan.reviewers.len();
    for (site, what) in [
        (SNAPSHOT_COMMIT, "ephemeral commit"),
        (SNAPSHOT_INTENT, "intent"),
        (SNAPSHOT_ADD, "add"),
    ] {
        assert_eq!(
            run.count_after(mark, site, HookPhase::Before),
            snapshots,
            "one {what} per snapshot, and there are {snapshots} of them"
        );
    }
    let mut fence = mark;
    for index in 0..snapshots {
        let commit = run.order_after(fence, SNAPSHOT_COMMIT, HookPhase::Before);
        let intent = run.order_after(fence, SNAPSHOT_INTENT, HookPhase::Before);
        let add = run.order_after(fence, SNAPSHOT_ADD, HookPhase::Before);
        assert!(
            commit < intent && intent < add,
            "O26, snapshot {index} of {snapshots}: the order was commit={commit}, \
             intent={intent}, add={add}"
        );
        fence = add + 1;
    }

    assert!(judgement.accepted());
    assert_eq!(judgement.gates.len(), 1);
    assert_eq!(judgement.reviews.len(), 2);
    assert!(
        !run.observed(
            EffectSiteId::Object(ObjectSite::CandidateCommitTree),
            HookPhase::Before
        ),
        "O27: the candidate commit is `candidate.rs`'s and nothing here may write one"
    );

    assert_eq!(
        capture.tree,
        git(&dispatched.worktree, &["write-tree"]),
        "the recorded tree is the worktree's index"
    );
    assert_eq!(capture.parent, dispatched.base.0);
}

#[test]
fn gates_and_reviewers_run_on_fresh_exact_snapshots_and_never_in_the_task_worktree() {
    let mut run = Run::started("snapshots");
    let dispatched = run.dispatch(ALPHA, 0);
    let plan = run.attempt_plan(ALPHA, 1);
    let mut process = Process::new();

    let started = context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("start");
    agent_edits(&dispatched.worktree);
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("capture");
    let review_inputs = run.review_inputs();
    let assessed = context!(run, process)
        .assess(
            dispatched.site(),
            &plan,
            &started,
            &capture,
            &review_inputs.diff,
            crate::ir::TaskKind::Implement,
        )
        .expect("the scaffold's adapter parses its own worker output");
    let judgement = context!(run, process)
        .judge(
            dispatched.site(),
            &plan,
            Judging {
                run: &started,
                capture: &capture,
                assessed: &assessed,
            },
            &review_inputs,
            &|pass| crate::review::ReviewInvocations {
                pass: started.identities.review_pass(pass, 0),
                reask: started.identities.review_reask(pass, 0),
            },
        )
        .expect("judge");

    let workspaces: Vec<PathBuf> = run
        .runner
        .ran()
        .into_iter()
        .filter(|ran| {
            matches!(
                ran.role,
                crate::runner::ExecutionRole::Gate | crate::runner::ExecutionRole::Review
            )
        })
        .map(|ran| ran.workspace)
        .collect();
    for workspace in &workspaces {
        assert_ne!(
            *workspace, dispatched.worktree,
            "a verification process ran in the worker's worktree"
        );
        assert!(
            workspace.starts_with(run.fixture.manager.execution_root().join("snapshots")),
            "{} is not an exact snapshot",
            workspace.display()
        );
    }
    let distinct: std::collections::BTreeSet<&PathBuf> = workspaces.iter().collect();
    assert_eq!(
        distinct.len(),
        3,
        "one snapshot for the gate set and one fresh per reviewer, never shared across roles \
         or between reviewers: {workspaces:?}"
    );
    assert_eq!(
        judgement.reviews.len(),
        2,
        "both passes produced a record; `AttemptRecord.reviews` being empty \
         MEANS nothing was reviewed, so a pass that ran and recorded nothing \
         would write a false statement into the log"
    );

    assert!(
        run.fixture.manager.intents().expect("intents").len() == 1,
        "only the task worktree's intent is left"
    );
    for workspace in &distinct {
        assert!(
            !workspace.exists(),
            "{} survived its judgement",
            workspace.display()
        );
    }
    assert_eq!(
        run.harness
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .count(SNAPSHOT_REMOVE, HookPhase::After),
        3,
        "three snapshots created, three removed"
    );
    assert!(process.balances());
}

#[test]
fn gates_take_no_slot_and_the_worker_and_reviewers_do() {
    let mut run = Run::started("slots");
    let dispatched = run.dispatch(ALPHA, 0);
    let plan = run.attempt_plan(ALPHA, 1);
    let mut process = Process::new();

    let started = context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("start");
    assert!(is_slotted(&started.identities.worker()));
    assert!(is_slotted(&started.identities.review_pass(0, 0)));
    assert!(!is_slotted(&started.identities.gate(0, 0)));

    let gate = started.identities.gate(0, 0);
    let refusal = process
        .ledger
        .register_slotted(
            &gate,
            SlotPair {
                agent: "claude-code".to_owned(),
                pool: None,
            },
            &Standing::of(run.emitter.fold(), &gate),
        )
        .expect_err("a gate takes no pair");
    assert!(
        refusal.to_string().contains("acquires no slot"),
        "{refusal}"
    );
    assert!(
        process.ledger.slots().is_empty(),
        "the refused gate left nothing in the slot table"
    );

    agent_edits(&dispatched.worktree);
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("capture");
    let review_inputs = run.review_inputs();
    let assessed = context!(run, process)
        .assess(
            dispatched.site(),
            &plan,
            &started,
            &capture,
            &review_inputs.diff,
            crate::ir::TaskKind::Implement,
        )
        .expect("the scaffold's adapter parses its own worker output");
    context!(run, process)
        .judge(
            dispatched.site(),
            &plan,
            Judging {
                run: &started,
                capture: &capture,
                assessed: &assessed,
            },
            &review_inputs,
            &|pass| crate::review::ReviewInvocations {
                pass: started.identities.review_pass(pass, 0),
                reask: started.identities.review_reask(pass, 0),
            },
        )
        .expect("judge");

    let ran = run.runner.ran();
    assert_eq!(ran.len(), 4, "one worker, one gate, two reviewers");
    assert_eq!(ran[0].role, crate::runner::ExecutionRole::Implement);
    assert_eq!(
        ran[0].command, plan.worker,
        "the worker's request carries the plan's command, not a rebuilt one"
    );
    assert_eq!(ran[1].command, plan.gates[0].command);
    assert_eq!(ran[1].role, crate::runner::ExecutionRole::Gate);
    assert!(
        ran[1].agent.is_none(),
        "a gate runs no agent CLI and is bound to no agent"
    );
    assert_eq!(ran[2].role, crate::runner::ExecutionRole::Review);
    assert_eq!(ran[3].role, crate::runner::ExecutionRole::Review);
    assert_ne!(
        ran[2].agent, ran[3].agent,
        "the two reviewers are two agents, so a pair taken for one is not the other's"
    );
    assert!(process.balances(), "every pair and registration settled");
}

#[test]
fn a_worker_runs_under_the_credential_profile_its_plan_names() {
    for (name, planned) in [
        ("planned-profile", Some(PathBuf::from("/profiles/spare"))),
        ("planned-no-profile", None),
    ] {
        let mut run = Run::started(name);
        let dispatched = run.dispatch(ALPHA, 0);
        let plan = AttemptPlan {
            credential_profile: planned.clone(),
            ..run.attempt_plan(ALPHA, 1)
        };
        let mut process = Process::new();

        context!(run, process)
            .start(dispatched.site(), &plan)
            .expect("the attempt starts");

        let ran = run.runner.ran();
        assert_eq!(ran.len(), 1, "one worker, and nothing else yet");
        assert_eq!(ran[0].role, crate::runner::ExecutionRole::Implement);
        assert_eq!(
            ran[0].request.credential_profile, planned,
            "the worker's request does not carry the credential profile its attempt's plan names"
        );
    }
}

#[test]
fn a_retry_verifies_once_then_appends_then_spawns() {
    let mut run = Run::started("o24");
    let dispatched = run.dispatch(ALPHA, 0);
    let mut process = Process::new();

    let plan = run.attempt_plan(ALPHA, 1);
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the first attempt");
    let tree = retained_tree(&dispatched.worktree);
    assert_ne!(
        tree,
        git(
            &run.fixture.base,
            &["rev-parse", &format!("{}^{{tree}}", dispatched.base.0)]
        ),
        "the retained tree must differ from the base's, or `HoldsTree` and `AtBase` \
         cannot be told apart"
    );
    run.retain(ALPHA, GENERATION, 1);
    assert!(matches!(
        run.emitter.generation_class(ALPHA, GENERATION),
        GenerationClass::RetainedIdle { .. }
    ));

    let mark = run.mark();
    let mut reservations = Reservations::new();
    let outcome = settle_retry(&mut run, &mut reservations, &dispatched, &tree);
    let RetryOutcome::Start(authorized) = outcome else {
        panic!("a retained worktree that verifies starts the attempt");
    };
    assert!(
        !reservations.is_empty(),
        "`permits.provisional_reservations` calls the reservation the bridge between the \
         selection and its first append, and nothing is holding it"
    );
    assert_eq!(
        run.count_after(mark, VERIFY, HookPhase::Before),
        1,
        "the retry observed the worktree exactly once"
    );

    let retry = authorized_plan(&run, &authorized);
    let started = context!(run, process)
        .start(dispatched.site(), &retry)
        .expect("the retry starts");
    reservations
        .convert(ALPHA, ReservationKind::Retry)
        .expect("converted at `attempt_started(retry)`");
    assert!(
        reservations.balances(),
        "the reservation was taken once and settled once"
    );

    assert_eq!(
        run.count_after(mark, VERIFY, HookPhase::Before),
        1,
        "and still exactly once after the append: the second half of O24 re-observes nothing"
    );

    assert_eq!(
        run.count_after(mark, SCRUB, HookPhase::Before),
        0,
        "the retained worktree is reused, not rebuilt"
    );
    assert_eq!(
        git(&dispatched.worktree, &["write-tree"]),
        tree,
        "and it still holds the retained cumulative tree"
    );

    let verify = run.order_after(mark, VERIFY, HookPhase::Before);
    let append = run.order_after(mark, APPEND, HookPhase::Before);
    assert!(
        verify < append,
        "O24: this retry's verification is at {verify} and its append at {append}, and the \
         verification must come first"
    );
    assert_eq!(
        run.count_after(mark, APPEND, HookPhase::Before),
        1,
        "exactly one append for the retry"
    );

    let durable = run.emitter.durable_events();
    assert_eq!(
        durable.last().map(|event| &event.body),
        Some(
            &crate::topology::events::TopologyEventBody::AttemptStarted {
                data: (*authorized).clone(),
            }
        ),
        "the appended event is not the one the verification authorized"
    );
    assert_eq!(authorized.generation, GENERATION);
    assert_eq!(
        authorized.attempt,
        crate::topology::events::AttemptNumber(2),
        "a retry is a new attempt number"
    );
    assert_eq!(
        authorized.resume_session,
        Some(SessionId(RETAINED_SESSION.to_owned())),
        "and it resumes the session the generation retained"
    );

    assert_eq!(
        run.runner.ran().len(),
        2,
        "the retry's worker is the second process, and it ran after the append"
    );
    assert_eq!(
        run.runner.ran()[1].invocation,
        started.identities.worker(),
        "INV-20: a retry is a new attempt number, so its worker is a new identity"
    );
    assert_eq!(
        run.runner.ran()[1]
            .durable_at_spawn
            .last()
            .map(String::as_str),
        Some("attempt_started"),
        "O24's fourth step: the retry's append is on disk when its worker is asked for"
    );
    assert_ne!(
        run.runner.ran()[0].invocation,
        run.runner.ran()[1].invocation
    );
    assert!(process.balances());
}

#[test]
fn a_retry_whose_retained_worktree_fails_verification_closes_and_destroys_nothing() {
    let mut run = Run::started("inv06");
    let dispatched = run.dispatch(ALPHA, 0);
    let mut process = Process::new();

    let plan = run.attempt_plan(ALPHA, 1);
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the first attempt");
    let tree = retained_tree(&dispatched.worktree);
    let base_tree = git(
        &run.fixture.base,
        &["rev-parse", &format!("{}^{{tree}}", dispatched.base.0)],
    );
    assert_ne!(
        tree, base_tree,
        "the retained tree must differ from the base's, or a recreate at the base would \
         reproduce it and this test could not tell the two apart"
    );
    run.retain(ALPHA, GENERATION, 1);

    let lock = git_dir(&dispatched.worktree).join("index.lock");
    write_file(&lock, b"");

    let durable_before = run.emitter.durable_kinds();
    let mark = run.mark();
    let mut reservations = Reservations::new();
    let outcome = settle_retry(&mut run, &mut reservations, &dispatched, &tree);

    let RetryOutcome::Close { closed, failure } = outcome else {
        panic!("a retained worktree that does not verify is not retried into");
    };
    assert_eq!(
        failure,
        VerifyFailure::Residue(ResidueElement::IndexLock),
        "what `Worktree.Verify` actually observed"
    );
    assert_eq!(closed.reason, GenerationCloseReason::WorktreeMissing);
    assert_eq!(closed.key, ALPHA);
    assert_eq!(closed.generation, GENERATION);
    assert!(
        reservations.is_empty() && reservations.balances(),
        "a pre-append failure left the provisional `{{pipeline}}` reservation held"
    );

    assert_eq!(
        run.count_after(mark, VERIFY, HookPhase::Before),
        1,
        "the retry verified exactly once"
    );
    assert_eq!(
        run.count_after(mark, SCRUB, HookPhase::Before),
        0,
        "INV-06: a retained worktree is never removed by a retry"
    );
    assert_eq!(
        run.count_after(mark, APPEND, HookPhase::Before),
        0,
        "O24: nothing durable follows a verification that failed"
    );
    assert_eq!(
        run.emitter.durable_kinds(),
        durable_before,
        "and in particular no `attempt_started(retry)` claiming the retained session"
    );
    assert_eq!(
        run.emitter.generation_class(ALPHA, GENERATION),
        GenerationClass::RetainedIdle {
            session: SessionId(RETAINED_SESSION.to_owned()),
            incarnation: crate::topology::events::Epoch(0),
        },
        "the generation closes at the closure's append and not before it"
    );
    assert!(
        run.runner.ran().len() == 1,
        "only the first attempt's worker ever ran; the retry asked for no process"
    );

    run.emitter
        .emit(
            TopologyEventBody::GenerationClosed { data: closed },
            &mut run.hooks,
        )
        .expect("`generation_closed{WorktreeMissing}` is the tabled recovery");
    assert!(
        matches!(
            run.emitter.generation_class(ALPHA, GENERATION),
            GenerationClass::Closed
        ),
        "the retained generation is closed, not rebuilt"
    );
    assert_eq!(
        run.count_after(mark, SCRUB, HookPhase::Before),
        0,
        "and closing it removed nothing either"
    );

    assert!(
        dispatched.worktree.is_dir(),
        "the retained worktree is still there"
    );
    remove_file(&lock);
    assert_eq!(
        git(&dispatched.worktree, &["write-tree"]),
        tree,
        "and it still holds the cumulative tree the generation retained, byte for byte"
    );
    assert!(process.balances());
}

#[test]
fn a_refused_slot_acquisition_settles_the_registration_it_took() {
    let mut run = Run::started("slotrefusal");
    let dispatched = run.dispatch(ALPHA, 0);
    let plan = run.attempt_plan(ALPHA, 1);
    let mut process = Process::new();

    let squatter = crate::engine::topology::identity::PreflightIdentities::agent(AGENT, 9)
        .expect("a probe identity of the worker's agent");
    let admission = process
        .ledger
        .register_slotted(
            &squatter,
            SlotPair {
                agent: AGENT.to_owned(),
                pool: Some("scaffold-pool".to_owned()),
            },
            &Standing::preflight(),
        )
        .expect("the squatter registers");
    assert_eq!(
        admission,
        crate::engine::topology::identity::Admission::Granted,
        "the squatter holds the worker's agent slot, or this test proves nothing"
    );

    let worker = AttemptIdentities::new(dispatched.key, dispatched.generation, plan.attempt)
        .worker()
        .render();
    let error = context!(run, process)
        .start(dispatched.site(), &plan)
        .expect_err("a worker whose pair is held cannot be granted at once, and refuses");
    assert!(
        error.to_string().contains(
            "The coordinator never blocks on an entitlement, provisional reservation, or slot"
        ),
        "the refusal must carry INV-18's sentence, and said: {error}"
    );
    assert!(
        error.to_string().contains(&squatter.render()),
        "the refusal must name the hold that leaked: {error}"
    );
    assert!(
        process.ledger.slots().pending().is_empty(),
        "the withdrawn request left the queue: {:?}",
        process.ledger.slots().pending()
    );
    process
        .ledger
        .complete(&squatter)
        .expect("the squatter's process ended");

    assert!(
        !process.ledger.running().contains(&worker.as_str()),
        "the worker's registration was abandoned `Running`: {:?}",
        process.ledger.running()
    );
    assert!(
        process.ledger.balances(),
        "and the ledger no longer balances, so a real leak would be indistinguishable from \
         this: {:?}",
        process.ledger.running()
    );
    assert_eq!(
        process.ledger.cancelled(),
        1,
        "cancelled, not completed: no process ran"
    );
    assert_eq!(
        process.ledger.completed(),
        1,
        "the one completion is the squatter's, released after its process ended"
    );
    assert_eq!(
        process.ledger.duplicates(),
        0,
        "and it was settled exactly once"
    );

    assert_eq!(
        run.emitter.durable_kinds().last().copied(),
        Some("attempt_started"),
        "the refusal is after O23's append, which is where the register sits"
    );
    assert!(
        run.runner.ran().is_empty(),
        "and the Runner was never reached"
    );
}

/// What the judge says of `snapshot` in an integration whose one gate passes and which has no
/// reviewer.
#[cfg(unix)]
fn judged_with_one_gate(run: &mut Run, snapshot: SnapshotOf) -> Judgement {
    const SEQUENCE: u32 = 1;

    let mut process = Process::new();
    let gates = run.attempt_plan(ALPHA, 1).gates;
    let inputs = run.review_inputs();
    let identities = SequenceIdentities::new(crate::topology::events::SequenceId(SEQUENCE));
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::new();
    Judge {
        manager: &run.fixture.manager,
        hooks: &mut run.hooks,
        runner: &run.runner,
        standing: Standing::of(run.emitter.fold(), &identities.gate(0, 0)),
        registrar: &std::sync::Mutex::new(&mut process.ledger),
        carried: &crate::engine::topology::preflight::Carried::default(),
        adapters: &adapters,
        paths: &run.paths,
        reviews: &crate::engine::attempt::LegacyReviewPasses,
    }
    .judge(
        &Subject {
            snapshot,
            // So that the next snapshot of the same sequence finds its place free.
            disposal: SnapshotDisposal::AsEachRoleFinishes,
            names: JudgeNames::Integration {
                sequence: u64::from(SEQUENCE),
            },
            identities: JudgeIdentities::Sequence(identities),
            stem: format!("integration-s{SEQUENCE}"),
            gates: &gates,
            reviewers: &[],
            inputs: &inputs,
            prior_failure: None,
            invocations: &move |pass| review::ReviewInvocations {
                pass: identities.review_pass(pass, 0),
                reask: identities.review_reask(pass, 0),
            },
        },
        &mut NoReviewAccount,
    )
    .expect("the change is judged")
}

#[cfg(unix)]
#[test]
fn an_older_link_counts_only_when_the_change_altered_a_name_on_its_way() {
    use crate::workspace_manager::fixture::{create_dir, link_directory};

    /// The row's name, the change, and the lines the worker is shown for it.
    type Row<'r> = (&'r str, &'r dyn Fn(), &'r [&'r str]);

    let mut run = Run::started("older-links");
    let base = run.fixture.base.clone();
    let write = |names: &[&str], text: &str| {
        for name in names {
            write_file(&base.join(name), text.as_bytes());
        }
    };
    let link = |name: &str, target: &str| {
        link_directory(std::path::Path::new(target), &base.join(name));
    };
    let submodule = |name: &str| {
        let folder = base.join(name);
        create_dir(&folder);
        for args in [
            &["init", "-q", "--object-format=sha1"][..],
            &["config", "user.email", "tests@upstroke.local"],
            &["config", "user.name", "upstroke tests"],
            &["commit", "-q", "--allow-empty", "-m", "a submodule"],
        ] {
            git(&folder, args);
        }
    };
    let commit = |message: &str| {
        git(&base, &["add", "-A"]);
        git(&base, &["commit", "-q", "-m", message]);
        git(&base, &["rev-parse", "HEAD"])
    };

    // The run's own files are in the checkout too, and belong to no commit.
    write(&[".git/info/exclude"], ".upstroke/\n");
    write(
        &[
            "folder/one.txt",
            "folder/two.txt",
            "old/one.txt",
            "turned/kept.txt",
        ],
        "the operator's\n",
    );
    create_dir(&base.join("switched"));
    submodule("module");
    submodule("modules/inner");
    for (name, target) in [
        ("absolute", "/no-such-folder"),
        ("by-module", "module/../../outside"),
        ("by-modules", "modules/../../outside"),
        ("by-switched", "switched/../../outside"),
        ("by-turned", "turned/link/../../outside"),
        ("dead", "made/../../outside"),
        ("emptied", "old/../../outside"),
        ("first", "second"),
        ("second", "chained/../../outside"),
        ("switched/item", "../folder"),
        ("through", "folder/../../outside"),
        ("turned/link", "../modules"),
    ] {
        link(name, target);
    }
    let head = commit("the operator's files and links");

    let mut wrong = Vec::new();
    let mut check = |row: &str, commit: &str, expected: &[&str]| {
        let object = |id: &str| ObjectId::new(id.to_owned()).expect("Git printed an object id");
        let tree = tree_of(&run, commit);
        for (kind, snapshot) in [
            (
                "tree",
                SnapshotOf::Tree {
                    tree: object(&tree),
                    parent: object(&head),
                },
            ),
            (
                "commit",
                SnapshotOf::Commit {
                    commit: object(commit),
                    onto: object(&head),
                },
            ),
        ] {
            let judgement = judged_with_one_gate(&mut run, snapshot);
            let told = judgement
                .failure
                .as_ref()
                .and_then(|failure| failure.feedback.as_deref())
                .unwrap_or_default();
            let shown: Vec<&str> = told
                .lines()
                .skip(1)
                .take_while(|line| !line.starts_with("No gate was run"))
                .collect();
            let passes = expected.is_empty();
            if shown != expected
                || judgement.gates.len() != usize::from(passes)
                || judgement.accepted() != passes
            {
                wrong.push(format!(
                    "{row}, judged as a {kind}: expected {expected:#?}, and {} gate(s) ran with \
                     the failure {:#?}",
                    judgement.gates.len(),
                    judgement.failure
                ));
            }
        }
    };

    // The head holds this change already, so there is nothing to commit.
    check("no change at all", &head, &[]);

    let through = r#""through" -> "folder/../../outside" (the change added "folder", on its way, or replaced or removed everything in it)"#;
    let dead_by_file = r#""dead" -> "made/../../outside" (the change added "made", on its way, or replaced or removed everything in it)"#;
    let dead_by_module =
        r#""dead" -> "made/../../outside" (the change altered "made", on its way)"#;
    let first = r#""first" -> "second" (the change added "chained", on its way, or replaced or removed everything in it)"#;
    let second = r#""second" -> "chained/../../outside" (the change added "chained", on its way, or replaced or removed everything in it)"#;
    let emptied = r#""emptied" -> "old/../../outside" (the change added "old", on its way, or replaced or removed everything in it)"#;
    let by_switched = r#""by-switched" -> "switched/../../outside" (the change added "switched", on its way, or replaced or removed everything in it)"#;
    let by_turned = r#""by-turned" -> "turned/link/../../outside" (the change altered "turned/link", on its way)"#;
    let rows: [Row<'_>; 15] = [
        (
            "one file of `folder` edited",
            &|| write(&["folder/one.txt"], "changed\n"),
            &[],
        ),
        (
            "both files of `folder` edited",
            &|| write(&["folder/one.txt", "folder/two.txt"], "changed\n"),
            &[],
        ),
        (
            "new files with names like the links'",
            &|| {
                write(
                    &[
                        "not-absolute",
                        "docs/through",
                        "absolute\n",
                        "dead ",
                        "ABSOLU~1",
                        "caf\u{e9}",
                    ],
                    "new\n",
                );
            },
            &[],
        ),
        (
            "a new file whose whole name is the head's id",
            &|| write(&[head.as_str()], "new\n"),
            &[],
        ),
        (
            "a new file with a backslash in its name",
            &|| write(&["a\\b"], "new\n"),
            &[
                r#""absolute" -> "/no-such-folder""#,
                r#""by-module" -> "module/../../outside""#,
                r#""by-modules" -> "modules/../../outside""#,
                r#""by-switched" -> "switched/../../outside""#,
                r#""by-turned" -> "turned/link/../../outside""#,
                r#""dead" -> "made/../../outside""#,
                r#""emptied" -> "old/../../outside""#,
                r#""first" -> "second""#,
                r#""second" -> "chained/../../outside""#,
                r#""through" -> "folder/../../outside""#,
            ],
        ),
        (
            "a new file in `made`",
            &|| write(&["made/new.txt"], "new\n"),
            &[dead_by_file],
        ),
        (
            "a new file in `chained`",
            &|| write(&["chained/new.txt"], "new\n"),
            &[first, second],
        ),
        (
            "the one file of `old` removed",
            &|| remove_file(&base.join("old/one.txt")),
            &[emptied],
        ),
        (
            "a new link to a missing folder at the root",
            &|| link("new-link", "/no-such-folder-either"),
            &[r#""new-link" -> "/no-such-folder-either""#],
        ),
        (
            "both files of `folder` removed and folder/three.txt added",
            &|| {
                remove_file(&base.join("folder/one.txt"));
                remove_file(&base.join("folder/two.txt"));
                write(&["folder/three.txt"], "new\n");
            },
            &[through],
        ),
        (
            "switched/item is a file now, not a link",
            &|| {
                remove_file(&base.join("switched/item"));
                write(&["switched/item"], "new\n");
            },
            &[by_switched],
        ),
        (
            "turned/link goes to ../folder now",
            &|| {
                remove_file(&base.join("turned/link"));
                link("turned/link", "../folder");
            },
            &[by_turned],
        ),
        (
            "a new link inside the checkout with a `..` after a name in its target",
            &|| link("new-inside", "folder/../old"),
            &[r#""new-inside" -> "folder/../old""#],
        ),
        (
            "a newer commit in the submodule `module`",
            &|| {
                git(
                    &base.join("module"),
                    &["commit", "-q", "--allow-empty", "-m", "a newer commit"],
                );
            },
            &[],
        ),
        // Last, because Git leaves a submodule's folder on the disk.
        (
            "a submodule at `made` that Git is told to ignore",
            &|| {
                // Git left `module` at the commit of the row before.
                git(
                    &base.join("module"),
                    &["reset", "-q", "--hard", "HEAD~1", "--"],
                );
                submodule("made");
                write(
                    &[".gitmodules"],
                    "[submodule \"made\"]\n\tpath = made\n\turl = ./made\n\tignore = all\n",
                );
            },
            &[dead_by_module],
        ),
    ];
    for (row, change, expected) in rows {
        change();
        let changed = commit(row);
        git(&base, &["reset", "-q", "--hard", &head, "--"]);
        check(row, &changed, expected);
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// Git writes this path from inside a checkout. With the checkout's folder in front the system does
// not take it.
#[cfg(target_os = "linux")]
#[test]
fn a_change_with_a_path_too_long_to_look_at_fails_before_its_gate() {
    let mut run = Run::started("long-path");
    let base = run.fixture.base.clone();
    let head = git(&base, &["rev-parse", "HEAD"]);
    let commit = |message: &str| {
        git(&base, &["commit", "-q", "-m", message]);
        git(&base, &["rev-parse", "HEAD"])
    };

    // It goes into the index alone, because nothing can make it on the disk by its whole name.
    let path = format!(
        "{}{}",
        format!("{}/", "n".repeat(99)).repeat(40),
        "n".repeat(95)
    );
    assert_eq!(path.len(), 4_095, "the longest path that Linux takes");
    let blob = git(&base, &["rev-parse", "HEAD:a.txt"]);
    git(
        &base,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("100644,{blob},{path}"),
        ],
    );
    let added = commit("a long path");
    write_file(&base.join("a.txt"), b"edited\n");
    git(&base, &["add", "--", "a.txt"]);
    let edited = commit("an edit on top of the long path");
    git(&base, &["reset", "-q", "--hard", &head, "--"]);

    let object = |id: &str| ObjectId::new(id.to_owned()).expect("Git printed an object id");
    let added_tree = tree_of(&run, &added);
    // Each checkout is made where the one before it was, so that one could be removed.
    for (case, snapshot) in [
        (
            "the tree with the long path",
            SnapshotOf::Tree {
                tree: object(&added_tree),
                parent: object(&head),
            },
        ),
        (
            "the commit that adds the long path",
            SnapshotOf::Commit {
                commit: object(&added),
                onto: object(&head),
            },
        ),
        (
            "an edit where the long path was there before",
            SnapshotOf::Commit {
                commit: object(&edited),
                onto: object(&added),
            },
        ),
    ] {
        let judgement = judged_with_one_gate(&mut run, snapshot);
        assert_eq!(judgement.gates.len(), 0, "{case}: no gate runs");
        assert!(!judgement.accepted(), "{case}");
        let failure = judgement
            .failure
            .unwrap_or_else(|| panic!("{case}: the change fails"));
        assert_eq!(
            failure.kind,
            crate::ladder::FailureKind::GateFailed,
            "{case}"
        );
        assert!(
            failure.reason.contains(
                "not run, because a path in its checkout is too long to look at: \"nnnnnnnn"
            ),
            "{case}: {}",
            failure.reason
        );
    }
}
