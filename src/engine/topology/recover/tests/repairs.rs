use super::*;
use crate::agent::ListedModel;
use crate::engine::topology::attempt::AttemptPlans;
use crate::topology::events::FrozenQuestion;

#[derive(Debug, Clone, Copy)]
enum InterruptedRepairPrefix {
    /// `task_dispatched` durable, the process killed before `Worktree.Add`.
    NoWorktree,
    /// The worktree added and the materialization killed inside its message
    /// write: the held `MERGE_MSG.lock`, the form the kill sampler first found.
    HeldMessageLock,
    /// The materialization completed, its state files cleared by the funnel,
    /// and the process killed before `attempt_started`: a merged index at the
    /// base, which the quiescence rule reads as reusable.
    CompletedMaterialization,
}

/// `T-REPAIR-DISPATCH`: whatever the kill left between the repair's dispatch
/// and its first attempt, recovery (g) verifies the worktree at its recorded
/// base, recreates it when the verification fails, and materializes nothing
/// (`R6`); the resumed loop continues the same generation and materializes
/// exactly once — onto a fresh worktree, or onto the one a completed pick
/// left, whose index the funnel restores to the base's tree before it picks
/// again (a second pick onto the merged index is not a no-op: it applies the
/// hunk again) — so the observation recorded before the spawn is the one the
/// attempt ran on.
#[test]
fn a_repair_dispatch_interrupted_before_its_attempt_is_recreated_at_its_base_and_materialized_once()
{
    use crate::engine::topology::dispatch::Reuse;
    use crate::topology::effects::ResidueElement;
    use crate::workspace_manager::VerifyFailure;

    for prefix in [
        InterruptedRepairPrefix::NoWorktree,
        InterruptedRepairPrefix::HeldMessageLock,
        InterruptedRepairPrefix::CompletedMaterialization,
    ] {
        let fixture = Fixture::build(
            &format!("repair-prefix-{prefix:?}"),
            Damage {
                two_tasks: true,
                ..Damage::default()
            },
        );
        let (rejection, repair) = plant_rejected_repair(&fixture);
        assert!(
            matches!(
                rejection.repair.admission,
                crate::topology::events::SpawnAdmission::Runnable
            ),
            "{prefix:?}: one automatic repair is allowed, so the first is runnable"
        );
        append_events(&fixture, &[repair_dispatched(&rejection, repair, GEN)]);
        let head = rejection.rejecting_head.clone();
        let slot = crate::engine::topology::dispatch::task_slot(repair, GEN);
        let worktree = fixture.manager().slot_path(&slot);
        match prefix {
            InterruptedRepairPrefix::NoWorktree => {
                assert!(!worktree.exists());
            }
            InterruptedRepairPrefix::HeldMessageLock => {
                let worktree = plant_repair_worktree(&fixture, repair, head.as_str());
                crate::workspace_manager::fixture::write_file(
                    &worktree_git_dir(&worktree).join("MERGE_MSG.lock"),
                    b"side\n",
                );
            }
            InterruptedRepairPrefix::CompletedMaterialization => {
                plant_repair_worktree(&fixture, repair, head.as_str());
                fixture
                    .manager()
                    .repair_materialize(
                        &mut crate::workspace_manager::NoHooks,
                        &slot,
                        rejection.candidate.commit_sha.as_str(),
                    )
                    .expect("the creator's materialization completed");
            }
        }

        let harness = harness();
        let mut hooks = HarnessTopologyHooks::new(Arc::clone(&harness));
        let (recovered, handle) =
            resume_as(&fixture, RESUMER, &runtime_holding_the_record(), &mut hooks)
                .unwrap_or_else(|error| panic!("{prefix:?}: the resume converges: {error}"));
        let expected_reuse = match prefix {
            InterruptedRepairPrefix::NoWorktree => Reuse::Recreated {
                failure: VerifyFailure::NotRegistered,
            },
            InterruptedRepairPrefix::HeldMessageLock => Reuse::Recreated {
                failure: VerifyFailure::Residue(ResidueElement::MergeMsg),
            },
            InterruptedRepairPrefix::CompletedMaterialization => Reuse::Verified,
        };
        assert_eq!(
            recovered.recreated,
            vec![(repair, GEN, expected_reuse)],
            "{prefix:?}: (g) acts on exactly the repair's open generation: recreated when \
             the kill left it non-quiescent, reused when the completed pick left it at its \
             base with no state file"
        );
        assert_eq!(
            crate::workspace_manager::fixture::git(&worktree, &["rev-parse", "HEAD"]),
            head.0,
            "{prefix:?}: at its recorded base, the head that rejected the candidate"
        );
        assert_eq!(
            harness
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .count(REPAIR_MATERIALIZE, HookPhase::Before),
            0,
            "{prefix:?}: recovery materializes nothing (`R6`): a recreated repair worktree is \
             at its base and the continuation is what materializes it"
        );

        let seams = DriveSeams::default();
        let runner = driven_runner(&seams);
        let driven = drive_handle(&fixture, handle, &seams, 2, &runner, &mut hooks);
        assert!(
            matches!(
                driven.progress.first(),
                Some(Ok(Progress::Settled {
                    key,
                    accepted: true,
                    ..
                })) if *key == repair
            ),
            "{prefix:?}: the loop continues the recreated generation through its first attempt \
             to a candidate: {:?}",
            driven.progress
        );
        assert!(
            matches!(
                driven.progress.get(1),
                Some(Ok(Progress::Integrated {
                    key,
                    sequence: crate::topology::events::SequenceId(2),
                    ..
                })) if *key == repair
            ),
            "{prefix:?}: and the lineage candidate merges: {:?}",
            driven.progress
        );
        let dispatches = repair_dispatches(&driven.log, repair);
        assert_eq!(
            dispatches.len(),
            1,
            "{prefix:?}: `T-REPAIR-DISPATCH` continues the dispatched generation; a second \
             dispatch would be a fresh generation the kill did not earn"
        );
        let starts = attempt_starts_of(&driven.log, repair);
        assert_eq!(starts.len(), 1, "{prefix:?}: one attempt");
        assert_eq!(
            starts[0].materialization_observed,
            Some(crate::topology::events::Materialization::Clean),
            "{prefix:?}: the observation recorded before the spawn is the continuation's"
        );
        assert_eq!(
            harness
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .count(REPAIR_MATERIALIZE, HookPhase::Before),
            1,
            "{prefix:?}: the continuation materializes exactly once, whatever the kill left"
        );
        let worker = runner
            .runs()
            .into_iter()
            .find(|run| run.role == crate::runner::ExecutionRole::Implement)
            .unwrap_or_else(|| panic!("{prefix:?}: the repair worker was invoked"));
        assert_eq!(
            worker.checkout.get("candidate.txt").map(String::as_str),
            Some("the candidate edit\n"),
            "{prefix:?}: the worker is handed the protected source's bytes, whatever the kill \
             left: {:?}",
            worker.checkout
        );
        let fold = replayed(&fixture);
        assert_eq!(
            fold.task_state(ALPHA),
            Some(TaskState::Merged),
            "{prefix:?}"
        );
        assert_eq!(
            fold.task_state(repair),
            Some(TaskState::Merged),
            "{prefix:?}"
        );
        assert!(driven.invocations_balance, "{prefix:?}");
        assert_eq!(driven.entitlements_held, 0, "{prefix:?}");
    }
}

/// `R11` across a budget stop: the rejected candidate's ref is what keeps the
/// repair's source reachable, the stop and the resume prune nothing of it, and
/// the repair dispatches from it once the next epoch opens.
#[test]
fn a_rejected_candidates_ref_survives_a_budget_stop_and_the_repair_dispatches_after_the_resume() {
    let fixture = Fixture::build(
        "budget-lineage",
        Damage {
            two_tasks: true,
            ..Damage::default()
        },
    );
    let (rejection, repair) = plant_rejected_repair(&fixture);
    append_events(
        &fixture,
        &[TopologyEventBody::BudgetExceeded {
            data: BudgetExceeded4 {
                epoch: Epoch(0),
                budget: BudgetKind::Run,
                limit_usd: 1.0,
                spent_usd: 2.0,
                key: Some(repair),
            },
        }],
    );
    let candidate_ref = rejection.candidate.candidate_ref.clone();
    assert!(
        replayed(&fixture).budget_stop().is_some(),
        "the fixture must carry a stop, or this test proves nothing"
    );
    assert_eq!(
        ref_target(&fixture, candidate_ref.as_str()).as_deref(),
        Some(rejection.candidate.commit_sha.as_str()),
        "the rejected candidate is protected by its candidates ref when the run stops"
    );

    let driven = drive(&fixture, &DriveSeams::default(), 1);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Settled {
                key,
                accepted: true,
                ..
            })) if *key == repair
        ),
        "the resume opens the next epoch and the repair dispatches from the protected \
         candidate: {:?}",
        driven.progress
    );
    assert_eq!(
        ref_target(&fixture, candidate_ref.as_str()).as_deref(),
        Some(rejection.candidate.commit_sha.as_str()),
        "and the ref is still there afterwards: it is pruned only by finalization"
    );
    let dispatches = repair_dispatches(&driven.log, repair);
    assert_eq!(dispatches.len(), 1);
    assert_eq!(
        dispatches[0].source_candidate.as_ref(),
        Some(&rejection.candidate)
    );
    assert!(replayed(&fixture).budget_stop().is_none());
}

/// `ST-12` at the loop: a repair whose Mid floor intersects its root's frozen
/// ladder empty is admitted `HumanBinding`; the person names an agent, the
/// answer carries the one-off binding derived once at ingest (E2, `R1`/`R2`:
/// the repair ladder's floor, pinned, the catalogue's lowest model at or above
/// it, the policy's effort for that tier), and the repair runs under exactly
/// that binding.
#[test]
fn a_one_off_binding_answer_activates_a_repair_no_frozen_rung_can_run() {
    for delivery in [AnswerDelivery::Polled, AnswerDelivery::Blocking] {
        one_off_binding_answer_activates_the_repair(delivery);
    }
}

/// `ST-12` with the answer arriving by one path only. The `Blocking` arm is
/// the one PR8's hard-block refusal would fail: PR #249's refusals review
/// restored that refusal (M11) and every test passed, because the polled
/// path had ingested the answer before the block was reached.
fn one_off_binding_answer_activates_the_repair(delivery: AnswerDelivery) {
    let fixture = Fixture::build(
        &format!("one-off-binding-{delivery:?}"),
        Damage {
            two_tasks: true,
            small_only: true,
            ..Damage::default()
        },
    );
    let (rejection, repair) = plant_rejected_repair(&fixture);
    let crate::topology::events::SpawnAdmission::HumanBinding { options, question } =
        &rejection.repair.admission
    else {
        panic!(
            "a Small-only root leaves the repair's Mid floor with no rung: {:?}",
            rejection.repair.admission
        );
    };
    assert_eq!(
        options,
        &vec![AGENT.to_owned()],
        "the options are the root's allowed agents"
    );

    let driven = drive(
        &fixture,
        &DriveSeams {
            answer: Some(crate::ir::Answer::Answered {
                text: AGENT.to_owned(),
            }),
            answer_delivery: delivery,
            ..DriveSeams::default()
        },
        3,
    );
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Answered {
                key,
                declined: false,
                ..
            })) if *key == repair
        ),
        "step 1 ingests the binding answer: {:?}",
        driven.progress
    );
    assert!(
        matches!(
            driven.progress.get(1),
            Some(Ok(Progress::Settled {
                key,
                accepted: true,
                ..
            })) if *key == repair
        ),
        "step 2 runs the repair under the one-off binding to a candidate: {:?}",
        driven.progress
    );
    assert!(
        matches!(
            driven.progress.get(2),
            Some(Ok(Progress::Integrated { key, .. })) if *key == repair
        ),
        "step 3 merges the lineage: {:?}",
        driven.progress
    );

    let answers = answers_of(&driven.log, repair);
    assert_eq!(answers.len(), 1);
    assert_eq!(
        answers[0].answer,
        crate::topology::events::Answer4::Answered {
            option_index: 0,
            binding_override: Some(crate::topology::events::BindingOverride {
                key: repair,
                question: question.id.clone(),
                option_index: 0,
                agent: AGENT.to_owned(),
                model: "claude-sonnet-4-5".to_owned(),
                effort: Effort::High,
            }),
        },
        "the answer carries the five-field override, derived once at ingest: the \
         catalogue's lowest `{AGENT}` model at or above the repair ladder's Mid floor and \
         the policy's Mid effort"
    );
    let starts = attempt_starts_of(&driven.log, repair);
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].rung, 0);
    assert_eq!(
        starts[0].binding,
        RungBinding {
            tier: Tier::Mid,
            agent: AGENT.to_owned(),
            model: "claude-sonnet-4-5".to_owned(),
            pinned: true,
            effort: Effort::High,
        },
        "the attempt runs under the override at the floor, pinned: not under the root's \
         Small rung, which the repair's floor excludes"
    );
    assert_eq!(
        starts[0].materialization_observed,
        Some(crate::topology::events::Materialization::Clean)
    );
    let fold = replayed(&fixture);
    assert_eq!(fold.task_state(ALPHA), Some(TaskState::Merged));
    assert_eq!(fold.task_state(repair), Some(TaskState::Merged));
    assert!(driven.invocations_balance);
    assert_eq!(driven.entitlements_held, 0);
}

/// What a one-off binding for [`CODEX`] picks at the repair floor, where it runs at high effort.
const CODEX_ONE_OFF: &str = "gpt-6-astra";

/// The list entry that supports the one-off binding. The model retires one second after the time
/// that `Frozen` shows, which is long past by the clock of the system.
fn supported_one_off() -> ListedModel {
    ListedModel {
        name: CODEX_ONE_OFF.to_owned(),
        efforts: vec![Effort::High],
        retirement_at: Some("2026-08-23T09:41:03Z".to_owned()),
    }
}

/// What the probes of a run report where the Codex CLI lists `model` and no other.
fn codex_listing(model: ListedModel) -> Vec<(String, Caps)> {
    let caps = Caps {
        version: "1.0".to_owned(),
        json_output: true,
        session_resume: true,
        cost_reporting: false,
        read_only_mode: true,
        acp: false,
        model_list: true,
        models: Some(vec![model]),
    };
    vec![(CODEX.to_owned(), caps)]
}

/// A run whose repair waits for a person to name its agent, and the question, which offers Codex.
fn repair_that_codex_may_run(tag: &str) -> (Fixture, FrozenQuestion) {
    let fixture = Fixture::build(
        tag,
        Damage {
            two_tasks: true,
            small_only: true,
            codex_probed: true,
            ..Damage::default()
        },
    );
    let (rejection, _repair) = plant_rejected_repair(&fixture);
    let question = rejection
        .repair
        .admission
        .question()
        .expect("a repair without a rung asks for an agent")
        .clone();
    (fixture, question)
}

/// The seams of a run whose person picks Codex and whose Codex CLI lists `model` and no other.
fn picking_codex(delivery: AnswerDelivery, model: ListedModel) -> DriveSeams {
    DriveSeams {
        answer: Some(crate::ir::Answer::Answered {
            text: CODEX.to_owned(),
        }),
        answer_delivery: delivery,
        caps: codex_listing(model),
        ..DriveSeams::default()
    }
}

#[test]
fn an_answer_that_picks_an_unsupported_binding_is_not_recorded() {
    for delivery in [AnswerDelivery::Polled, AnswerDelivery::Blocking] {
        unsupported_binding_answer_is_not_recorded(delivery);
    }
}

/// One run is resumed for each case in turn, so each resume checks the same answer again. The last
/// resume finds the support restored.
///
/// The polled answer is published once into the run directory, where the hard block reads it too.
fn unsupported_binding_answer_is_not_recorded(delivery: AnswerDelivery) {
    let (fixture, question) =
        repair_that_codex_may_run(&format!("unsupported-binding-{delivery:?}"));
    let repair = question.key;
    let published = delivery == AnswerDelivery::Polled;
    if published {
        let paths = crate::rundir::RunPaths::with_private_root(
            &fixture.repo_root,
            &fixture.started.run_id,
            &fixture.private_root,
        );
        paths.create().expect("the run directories are creatable");
        publish_answer_file(&paths.answers(), &question.id, CODEX);
    }
    let codex_lists = |model| DriveSeams {
        answers_from_run_dir: published,
        ..picking_codex(delivery, model)
    };
    let cases = [
        (
            ListedModel {
                name: CODEX_RUNG.to_owned(),
                ..supported_one_off()
            },
            format!("codex 1.0 does not list model `{CODEX_ONE_OFF}`"),
        ),
        (
            ListedModel {
                efforts: Effort::ALL
                    .into_iter()
                    .filter(|effort| *effort != Effort::High)
                    .collect(),
                ..supported_one_off()
            },
            format!("codex 1.0 lists model `{CODEX_ONE_OFF}` without the effort level `high`"),
        ),
        (
            ListedModel {
                retirement_at: Some(TS.to_owned()),
                ..supported_one_off()
            },
            format!("model `{CODEX_ONE_OFF}` was retired on {TS}"),
        ),
    ];
    for (model, reason) in cases {
        let mut expected = durable_kinds(&fixture);
        expected.push("run_resumed".to_owned());
        let seams = codex_lists(model);
        let runner = driven_runner(&seams);
        let mut warned = Vec::new();
        let driven = drive_observing(&fixture, &seams, 1, &runner, &mut |_, run| {
            warned = run
                .warnings()
                .iter()
                .filter(|warning| warning.contains(question.id.as_str()))
                .cloned()
                .collect();
        });
        let Some(Err(error)) = driven.progress.first() else {
            panic!(
                "{delivery:?}: the answer went through although {reason}: {:?}",
                driven.progress
            );
        };
        assert_eq!(
            message(error),
            format!(
                "question {}: the chosen binding `{CODEX}/{CODEX_ONE_OFF}` at effort `high` \
                 cannot be used: {reason}. The answer was not recorded, and the task it is for \
                 was not started. Restore support in the recorded runner and resume this run, or \
                 start a new run with supported bindings.",
                question.id
            ),
            "{delivery:?}"
        );
        let warning = format!(
            "question {}: the chosen binding `{CODEX}/{CODEX_ONE_OFF}` at effort `high` cannot be \
             used: {reason}. The answer was not recorded, and the task it is for was not started. \
             The run's other work goes on. A published answer cannot be replaced: restore support \
             in the recorded runner and resume this run, or start a new run with supported \
             bindings.",
            question.id
        );
        assert_eq!(
            warned,
            if published { vec![warning] } else { Vec::new() },
            "{delivery:?}: only an answer that is polled is warned of"
        );
        assert_eq!(
            durable_kinds(&fixture),
            expected,
            "{delivery:?}: {reason}: the log holds more than the record of the resume"
        );
        let runs = runner.runs();
        assert!(
            runs.is_empty(),
            "{delivery:?}: {reason}: a process ran: {runs:?}"
        );
        let fold = replayed(&fixture);
        assert!(
            fold.open_questions()
                .is_some_and(|open| open.contains_key(&question.id)),
            "{delivery:?}: {reason}: the question is closed"
        );
        assert_eq!(fold.task_state(repair), Some(TaskState::AwaitingInput));
    }

    let driven = drive(&fixture, &codex_lists(supported_one_off()), 1);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Answered {
                key,
                declined: false,
                ..
            })) if *key == repair
        ),
        "{delivery:?}: the same answer is recorded once the support is back: {:?}",
        driven.progress
    );
    assert_eq!(answers_of(&driven.log, repair).len(), 1, "{delivery:?}");
}

#[test]
fn an_answer_that_picks_a_supported_binding_is_recorded_as_before() {
    for delivery in [AnswerDelivery::Polled, AnswerDelivery::Blocking] {
        supported_binding_answer_is_recorded(delivery);
    }
}

fn supported_binding_answer_is_recorded(delivery: AnswerDelivery) {
    let (fixture, question) = repair_that_codex_may_run(&format!("supported-binding-{delivery:?}"));
    let repair = question.key;
    let option_index = question
        .options
        .iter()
        .position(|option| option == CODEX)
        .and_then(|index| u32::try_from(index).ok())
        .expect("codex is among the agents the question offers");

    let driven = drive(&fixture, &picking_codex(delivery, supported_one_off()), 3);
    assert!(
        matches!(
            driven.progress.as_slice(),
            [
                Ok(Progress::Answered { key: answered, declined: false, .. }),
                Ok(Progress::Settled { key: settled, accepted: true, .. }),
                Ok(Progress::Integrated { key: integrated, .. }),
            ] if [answered, settled, integrated].into_iter().all(|key| *key == repair)
        ),
        "{delivery:?}: the answer is recorded, and the repair runs and merges: {:?}",
        driven.progress
    );

    let answers = answers_of(&driven.log, repair);
    assert_eq!(answers.len(), 1, "{delivery:?}");
    assert_eq!(
        answers[0].answer,
        crate::topology::events::Answer4::Answered {
            option_index,
            binding_override: Some(crate::topology::events::BindingOverride {
                key: repair,
                question: question.id.clone(),
                option_index,
                agent: CODEX.to_owned(),
                model: CODEX_ONE_OFF.to_owned(),
                effort: Effort::High,
            }),
        },
        "{delivery:?}"
    );
    let starts = attempt_starts_of(&driven.log, repair);
    assert_eq!(starts.len(), 1, "{delivery:?}");
    assert_eq!(
        starts[0].binding,
        RungBinding {
            tier: Tier::Mid,
            agent: CODEX.to_owned(),
            model: CODEX_ONE_OFF.to_owned(),
            pinned: true,
            effort: Effort::High,
        },
        "{delivery:?}"
    );
}

/// The plans of a real run are `SharedPlans`. Without their list, every answer that picks Codex
/// would be refused.
#[test]
fn shared_plans_report_the_capabilities_they_hold() {
    let caps = codex_listing(supported_one_off());
    let plans = crate::engine::assembly::SharedPlans {
        adapters: Arc::new(crate::engine::topology::scaffold::ScaffoldAdapters::new()),
        paths: crate::rundir::RunPaths::from_parts(PathBuf::new(), PathBuf::new()),
        gates: Vec::new(),
        pools: Vec::new(),
        caps: caps.clone(),
        worker_timeout: Duration::from_secs(300),
        decisions: Vec::new(),
    };
    assert_eq!(plans.reported_caps(), caps);
}

#[test]
fn an_overridden_repair_that_exhausts_its_one_rung_parks_on_a_fresh_unblock_question() {
    let fixture = Fixture::build(
        "one-off-binding-exhausted",
        Damage {
            two_tasks: true,
            small_only: true,
            ..Damage::default()
        },
    );
    let (rejection, repair) = plant_rejected_repair(&fixture);
    let crate::topology::events::SpawnAdmission::HumanBinding { question, .. } =
        &rejection.repair.admission
    else {
        panic!(
            "a Small-only root leaves the repair's Mid floor with no rung: {:?}",
            rejection.repair.admission
        );
    };

    let driven = drive(
        &fixture,
        &DriveSeams {
            answer: Some(crate::ir::Answer::Answered {
                text: AGENT.to_owned(),
            }),
            gate_exit_code: Some(1),
            counting_question_ids: true,
            ..DriveSeams::default()
        },
        3,
    );
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Answered {
                key,
                declined: false,
                ..
            })) if *key == repair
        ),
        "step 1 ingests the binding answer: {:?}",
        driven.progress
    );
    let answers = answers_of(&driven.log, repair);
    assert!(
        matches!(
            answers.as_slice(),
            [answered] if matches!(
                &answered.answer,
                crate::topology::events::Answer4::Answered {
                    binding_override: Some(_),
                    ..
                }
            )
        ),
        "the one answer carries the one-off binding: {answers:?}"
    );
    assert!(
        replayed(&fixture).binding_override(repair).is_some(),
        "the override is recorded, so the repair's ladder is the one rung"
    );
    for step in [1, 2] {
        assert!(
            matches!(
                driven.progress.get(step),
                Some(Ok(Progress::Settled {
                    key,
                    accepted: false,
                    ..
                })) if *key == repair
            ),
            "step {}: the repair runs under the override and its gate fails: {:?}",
            step + 1,
            driven.progress
        );
    }

    let starts = attempt_starts_of(&driven.log, repair);
    assert_eq!(
        starts
            .iter()
            .map(|started| (started.rung, started.binding.tier, started.binding.pinned))
            .collect::<Vec<_>>(),
        vec![(0, Tier::Mid, true); 2],
        "both attempts ran on the override's one rung"
    );
    let finished: Vec<&AttemptFinished4> = driven
        .log
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::AttemptFinished { data } if data.key == repair => Some(&**data),
            _ => None,
        })
        .collect();
    assert_eq!(finished.len(), 2, "{finished:?}");
    assert!(
        finished.iter().all(|data| {
            data.record
                .failure
                .as_ref()
                .is_some_and(|failure| failure.kind == crate::ladder::FailureKind::GateFailed)
        }),
        "each attempt failed at the gate: {finished:?}"
    );
    assert!(
        matches!(
            &finished[0].settlement,
            AttemptSettlement::Closed {
                transition: SettlementTransition::Retry,
                ..
            }
        ),
        "the first failure retries on the one rung, inside its `attempts_per`: {:?}",
        finished[0].settlement
    );
    let AttemptSettlement::Closed {
        transition: SettlementTransition::Parked { question: parked },
        ..
    } = &finished[1].settlement
    else {
        panic!(
            "the second failure exhausts the one rung and parks for a person rather than \
             failing the lineage: {:?}",
            finished[1].settlement
        );
    };
    assert_eq!(parked.key, repair);
    assert_eq!(parked.kind, crate::ir::QuestionKind::Unblock);
    assert_ne!(
        parked.id, question.id,
        "a fresh question, not the admission question the binding answered"
    );
    assert!(
        parked.context.contains("2 attempt(s) across 1 rung(s)"),
        "the exhaustion is counted on one rung: {}",
        parked.context
    );

    let fold = replayed(&fixture);
    assert_eq!(fold.task_state(repair), Some(TaskState::AwaitingInput));
    assert_ne!(
        fold.task_state(ALPHA),
        Some(TaskState::Failed),
        "the lineage waits on the person; it is not failed"
    );
    let open: Vec<(crate::ir::QuestionId, crate::ir::QuestionKind)> = fold
        .open_questions()
        .expect("started")
        .values()
        .filter(|open| open.question.key == repair)
        .map(|open| (open.question.id.clone(), open.question.kind))
        .collect();
    assert_eq!(
        open,
        vec![(parked.id.clone(), crate::ir::QuestionKind::Unblock)],
        "the parked question is the repair's one open question"
    );
}

/// PR #249's conformance review, finding 1: with two agents offered, the
/// person picks the second by number at the production parser. That is a
/// one-off binding to the second agent — `option_index: 1`, the catalogue's
/// lowest model for it at or above the floor — and not a decline of the
/// lineage, which is what the parser's last-option rule made of it.
#[test]
fn picking_the_last_of_two_offered_agents_binds_the_repair_to_it_rather_than_declining() {
    let fixture = Fixture::build(
        "one-off-binding-second-agent",
        Damage {
            two_tasks: true,
            small_only: true,
            integration_second_opinion: true,
            ..Damage::default()
        },
    );
    let (_rejection, repair) = plant_rejected_repair(&fixture);
    let fold = replayed(&fixture);
    let open = fold
        .open_questions()
        .expect("started")
        .values()
        .find(|open| open.question.key == repair)
        .expect("the repair's admission question is open")
        .clone();
    let second_agent = crate::engine::topology::scaffold::REVIEW_AGENT;
    assert_eq!(
        open.question.options,
        vec![AGENT.to_owned(), second_agent.to_owned()],
        "the options are the root's two allowed agents, or this test proves nothing"
    );
    let rendered = crate::ir::Question {
        id: open.question.id.clone(),
        kind: open.question.kind,
        affected_tasks: Vec::new(),
        context: open.question.context.clone(),
        options: open.question.options.clone(),
    };
    let typed = crate::interaction::interpret(&rendered, "2\n");
    assert_eq!(
        typed,
        crate::ir::Answer::Answered {
            text: second_agent.to_owned()
        },
        "`2` at the prompt is the second agent, not a decline"
    );

    let driven = drive(
        &fixture,
        &DriveSeams {
            answer: Some(typed),
            ..DriveSeams::default()
        },
        3,
    );
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Answered {
                key,
                declined: false,
                ..
            })) if *key == repair
        ),
        "step 1 ingests a binding, not a decline: {:?}",
        driven.progress
    );
    let answers = answers_of(&driven.log, repair);
    assert_eq!(answers.len(), 1);
    let crate::topology::events::Answer4::Answered {
        option_index,
        binding_override: Some(binding),
    } = &answers[0].answer
    else {
        panic!("the answer is a one-off binding: {:?}", answers[0].answer);
    };
    assert_eq!(*option_index, 1, "the second option");
    assert_eq!(binding.option_index, 1);
    assert_eq!(binding.agent, second_agent);
    assert_eq!(
        binding.model,
        crate::catalog::CATALOG
            .iter()
            .filter(|entry| entry.agent == second_agent && entry.tier >= Tier::Mid)
            .min_by_key(|entry| entry.tier)
            .map(|entry| entry.model.to_owned())
            .expect("the catalogue has a model for the second agent at or above Mid"),
        "the catalogue's lowest model for the chosen agent at or above the floor"
    );
    assert!(
        matches!(
            driven.progress.get(1),
            Some(Ok(Progress::Settled {
                key,
                accepted: true,
                ..
            })) if *key == repair
        ),
        "step 2 runs the repair under the second agent: {:?}",
        driven.progress
    );
    let starts = attempt_starts_of(&driven.log, repair);
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].binding.agent, second_agent);
    assert!(starts[0].binding.pinned);
    assert_eq!(starts[0].binding.tier, Tier::Mid);
    let fold = replayed(&fixture);
    assert_eq!(
        fold.task_state(ALPHA),
        Some(TaskState::Merged),
        "the lineage merges instead of failing: {:?}",
        driven.progress
    );
    assert_eq!(fold.task_state(repair), Some(TaskState::Merged));
    assert!(driven.invocations_balance);
    assert_eq!(driven.entitlements_held, 0);
}

/// Declining a repair's admission question fails its lineage: the repair and
/// its root are terminal, the lineage lease is released, and with
/// `halts_run` the decline is also the run's halt.
#[test]
fn declining_a_repairs_admission_fails_its_lineage_and_halts_the_run_only_when_asked_to() {
    for (halts_run, delivery) in [
        (false, AnswerDelivery::Polled),
        (true, AnswerDelivery::Blocking),
    ] {
        let fixture = Fixture::build(
            &format!("decline-lineage-halts-{halts_run}"),
            Damage {
                two_tasks: true,
                small_only: true,
                ..Damage::default()
            },
        );
        let (_rejection, repair) = plant_rejected_repair(&fixture);
        let driven = drive(
            &fixture,
            &DriveSeams {
                answer: Some(crate::ir::Answer::Declined),
                answer_delivery: delivery,
                halts_run,
                ..DriveSeams::default()
            },
            2,
        );
        assert!(
            matches!(
                driven.progress.first(),
                Some(Ok(Progress::Answered {
                    key,
                    declined: true,
                    ..
                })) if *key == repair
            ),
            "halts_run={halts_run}: the decline is ingested: {:?}",
            driven.progress
        );
        let answers = answers_of(&driven.log, repair);
        assert_eq!(
            answers.first().map(|answered| &answered.answer),
            Some(&crate::topology::events::Answer4::Declined {
                decline_halts_run: halts_run
            }),
            "halts_run={halts_run}: the record says whether the decline halts"
        );
        let fold = replayed(&fixture);
        assert_eq!(
            fold.task_state(repair),
            Some(TaskState::Failed),
            "halts_run={halts_run}: the declined repair fails"
        );
        assert_eq!(
            fold.task_state(ALPHA),
            Some(TaskState::Failed),
            "halts_run={halts_run}: and its root with it: a lineage that a person declines \
             has no further repair to wait for"
        );
        assert!(
            !fold.leases().expect("started").any_candidate_or_lineage(),
            "halts_run={halts_run}: the lineage lease is released"
        );
        assert_eq!(
            fold.run_is_ending(),
            halts_run,
            "halts_run={halts_run}: the run ends on a decline exactly when the seam says so"
        );
        let expected = if halts_run {
            RunOutcome::Halted
        } else {
            RunOutcome::Complete
        };
        assert!(
            matches!(
                driven.progress.get(1),
                Some(Ok(Progress::Finished { outcome, closed: 0, .. })) if *outcome == expected
            ),
            "halts_run={halts_run}: with alpha failed and beta merged the run has only its \
             closure left, and closure ends it as `{expected:?}` with no generation to close: \
             {:?}",
            driven.progress
        );
        assert_eq!(
            replayed(&fixture).finished(),
            Some(&expected),
            "halts_run={halts_run}: the durable `run_finished` records the same outcome"
        );
        assert_eq!(driven.entitlements_held, 0, "halts_run={halts_run}");
    }
}

/// `ST-15` for a repair: the incarnation that retained a repair attempt's
/// session retries it in place, in the same generation, without
/// materializing again, and the retry records `Retained` as what it observed.
#[test]
fn a_repairs_same_session_retry_records_retained_and_is_not_materialized_again() {
    use crate::engine::topology::run::{RunSeams, TopologyRun};
    use crate::engine::topology::select::Ceiling;

    let fixture = Fixture::build(
        "repair-retry-in-place",
        Damage {
            two_tasks: true,
            ..Damage::default()
        },
    );
    let (rejection, repair) = plant_rejected_repair(&fixture);
    let caps = vec![(
        AGENT.to_owned(),
        Caps {
            version: "1.2.3".to_owned(),
            json_output: true,
            session_resume: true,
            cost_reporting: true,
            read_only_mode: true,
            acp: false,
            model_list: false,
            models: None,
        },
    )];
    let harness = harness();
    let (_recovered, handle) =
        resume_with_real_refs(&fixture, &harness).expect("the healthy resume completes");
    let mut run = TopologyRun::resumed(handle, fixture.inputs(), Ceiling::unlimited());
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&harness));
    let sleeper = RecordingSleeper::default();
    let manager = fixture.manager();
    let runner = RecordingRunner::editing();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::erroring();
    let paths = crate::rundir::RunPaths::with_private_root(
        &fixture.repo_root,
        &fixture.started.run_id,
        &fixture.private_root,
    );
    paths.create().expect("the run directories are creatable");
    let plans = crate::engine::assembly::FrozenPlans {
        adapters: &adapters,
        paths: &paths,
        gates: &[],
        pools: &[],
        caps: &caps,
        worker_timeout: std::time::Duration::from_secs(300),
        decisions: &[],
    };
    let seams = RunSeams {
        manager: &manager,
        clock: &Frozen,
        sleeper: &sleeper,
        runner: &runner,
        adapters: &adapters,
        paths: &paths,
        plans: &plans,
        reviews: &crate::engine::attempt::LegacyReviewPasses,
        input_policy: &crate::engine::attempt::LegacyReviewInputPolicy,
        answers: &crate::interaction::UnattendedAnswers,
        ids: &FixedIds,
        halts_run: false,
    };

    let first = run
        .step(&seams, &mut hooks)
        .expect("the repair dispatches, materializes and its first attempt settles");
    assert!(
        matches!(first, Progress::Settled { key, accepted: false, .. } if key == repair),
        "an agent error is not an acceptable attempt: {first:?}"
    );
    let second = run
        .step(&seams, &mut hooks)
        .expect("the retry runs in the retained generation");
    assert!(
        matches!(second, Progress::Settled { key, accepted: false, .. } if key == repair),
        "{second:?}"
    );

    let log = TopologyFold::parse_log(&fixture.log_bytes()).expect("the log parses");
    let dispatches = repair_dispatches(&log, repair);
    assert_eq!(
        dispatches.len(),
        1,
        "the retry is the same generation's second attempt, not a fresh dispatch"
    );
    assert_eq!(
        dispatches[0].source_candidate.as_ref(),
        Some(&rejection.candidate)
    );
    let starts: Vec<(u32, bool, Option<crate::topology::events::Materialization>)> =
        attempt_starts_of(&log, repair)
            .iter()
            .map(|started| {
                (
                    started.attempt.0,
                    started.resume_session.is_some(),
                    started.materialization_observed,
                )
            })
            .collect();
    assert_eq!(
        starts,
        vec![
            (
                1,
                false,
                Some(crate::topology::events::Materialization::Clean)
            ),
            (
                2,
                true,
                Some(crate::topology::events::Materialization::Retained)
            ),
        ],
        "the first attempt observed the pick; the same-session retry resumes the session \
         and records `Retained`: the worktree it re-enters is the one the first attempt left"
    );
    assert_eq!(
        harness
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .count(REPAIR_MATERIALIZE, HookPhase::Before),
        1,
        "the materialization ran once, for the generation; the retry re-runs none of it"
    );
    let resumed = runner
        .requests()
        .iter()
        .filter(|request| request.role == crate::runner::ExecutionRole::Implement)
        .filter(|request| request.command.args.iter().any(|arg| arg == "--resume"))
        .count();
    assert_eq!(
        resumed, 1,
        "exactly the second worker invocation resumes a session"
    );
    assert!(run.invocations_balance());
}

/// `T-ANSWER` through the production reader: a person publishes the answer into
/// the run directory's `answers/` while the engine is away, and the next step of
/// the next incarnation ingests it before selecting anything else.
#[test]
fn an_answer_published_into_the_run_directory_is_ingested_by_the_next_incarnations_first_step() {
    let tag = "answer-file";
    let fixture = Fixture::build(
        tag,
        Damage {
            two_tasks: true,
            no_automatic_repairs: true,
            ..Damage::default()
        },
    );
    the_runs_first_resume_by_an_incarnation_that_then_dies(&fixture, tag);
    let (rejection, repair) = plant_over_limit_repair(&fixture);
    prune_the_planted_candidate_pins(&fixture, &[ALPHA, BETA], tag);
    assert_the_creation_prefix_is_complete(&fixture, tag);
    let question = rejection
        .repair
        .admission
        .question()
        .expect("a human admission carries its question")
        .clone();
    let seams = DriveSeams {
        answers_from_run_dir: true,
        ..DriveSeams::default()
    };
    let first_drive = harness();
    let blocked = drive_hooked(
        &fixture,
        &seams,
        1,
        &mut HarnessTopologyHooks::new(Arc::clone(&first_drive)),
    );
    assert_no_repair_of_the_creation_prefix(&first_drive, tag);
    assert!(
        matches!(
            blocked.progress.first(),
            Some(Ok(Progress::Finished {
                outcome: RunOutcome::Parked,
                ..
            }))
        ),
        "with no answer file the hard block finds nobody and the run ends parked: {:?}",
        blocked.progress
    );
    assert_log_replays_twice_equal(&fixture, None, "with no answer file");

    let paths = crate::rundir::RunPaths::with_private_root(
        &fixture.repo_root,
        &fixture.started.run_id,
        &fixture.private_root,
    );
    let component = crate::util::filename_component(question.id.as_str());
    let stage = crate::rundir::stage_answer(
        &paths.answers(),
        &component,
        &crate::ir::Answer::Answered {
            text: question.options.first().expect("an option").clone(),
        },
        &mut crate::rundir::NoHooks,
    )
    .expect("the answer is staged");
    let partial = stage.path().to_path_buf();
    let staged = std::fs::read(&partial).expect("the staged answer");
    let unpublished = drive_observing(
        &fixture,
        &seams,
        1,
        &driven_runner(&seams),
        &mut |_, run| {
            assert_log_replays_twice_equal(
                &fixture,
                Some(run.fold()),
                "with the answer unpublished",
            )
        },
    );
    assert!(
        matches!(
            unpublished.progress.first(),
            Some(Ok(Progress::Finished {
                outcome: RunOutcome::Parked,
                ..
            }))
        ),
        "an answer staged and never published is not ingested, and the run parks again: {:?}",
        unpublished.progress
    );
    assert!(answers_of(&unpublished.log, repair).is_empty());
    assert_eq!(
        std::fs::read(&partial).expect("the staged answer"),
        staged,
        "the incarnation that ingested nothing left the partial byte-identical"
    );
    assert_eq!(
        crate::rundir::publish_answer(stage, &mut crate::rundir::NoHooks).expect("and published"),
        crate::interaction::AnswerPublication::Published
    );
    let answer_file = crate::interaction::answer_path(&paths.answers(), &question.id);
    let published = std::fs::read(&answer_file).expect("the published answer");

    let driven = drive_observing(
        &fixture,
        &seams,
        2,
        &driven_runner(&seams),
        &mut |step, run| {
            if step == 1 {
                assert!(
                    answer_file.is_file(),
                    "R21's read-never-take rule for the loop's ingestion: the published answer \
                     {} must still be present after the ingestion",
                    answer_file.display()
                );
                assert_eq!(
                    std::fs::read(&answer_file).expect("the answer file after the ingestion"),
                    published,
                    "R21's read-never-take rule for the loop's ingestion: the published answer \
                     must be byte-identical to what was published"
                );
            }
            if step == 2 {
                assert_log_replays_twice_equal(&fixture, Some(run.fold()), "after the ingestion");
            }
        },
    );
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Answered {
                key,
                declined: false,
                ..
            })) if *key == repair
        ),
        "the next incarnation's first step ingests the published answer: {:?}",
        driven.progress
    );
    assert!(
        matches!(
            driven.progress.get(1),
            Some(Ok(Progress::Settled {
                key,
                accepted: true,
                ..
            })) if *key == repair
        ),
        "and the activated repair runs: {:?}",
        driven.progress
    );
    let answers = answers_of(&driven.log, repair);
    assert_eq!(answers.len(), 1);
    assert_eq!(
        answers[0].via, "event-log",
        "the record names the production reader that ingested it"
    );
    assert_eq!(answers[0].question, question.id);
}

#[test]
fn an_answer_left_on_disk_under_a_budget_stop_is_ingested_once_by_the_resume_in_its_epoch_and_never_again()
 {
    let fixture = Fixture::build(
        "answers-stopped-epoch",
        Damage {
            two_tasks: true,
            no_automatic_repairs: true,
            ..Damage::default()
        },
    );
    let (rejection, repair) = plant_over_limit_repair(&fixture);
    let question = rejection
        .repair
        .admission
        .question()
        .expect("a human admission carries its question")
        .clone();
    append_events(
        &fixture,
        &[TopologyEventBody::BudgetExceeded {
            data: BudgetExceeded4 {
                epoch: Epoch(0),
                budget: BudgetKind::Run,
                limit_usd: 1.0,
                spent_usd: 2.0,
                key: Some(repair),
            },
        }],
    );
    let paths = crate::rundir::RunPaths::with_private_root(
        &fixture.repo_root,
        &fixture.started.run_id,
        &fixture.private_root,
    );
    paths.create().expect("the run directories are creatable");
    let component = crate::util::filename_component(question.id.as_str());
    let stage = crate::rundir::stage_answer(
        &paths.answers(),
        &component,
        &crate::ir::Answer::Answered {
            text: question.options.first().expect("an option").clone(),
        },
        &mut crate::rundir::NoHooks,
    )
    .expect("the answer is staged");
    assert_eq!(
        crate::rundir::publish_answer(stage, &mut crate::rundir::NoHooks).expect("and published"),
        crate::interaction::AnswerPublication::Published
    );
    let published = crate::interaction::answer_path(&paths.answers(), &question.id);
    let bytes = std::fs::read(&published).expect("the published answer");
    let stopped = replayed(&fixture);
    assert!(
        stopped.budget_stop().is_some()
            && stopped
                .open_questions()
                .is_some_and(|open| open.contains_key(&question.id)),
        "the durable state is budget-stopped in epoch 0 with the question open"
    );

    let seams = DriveSeams {
        answers_from_run_dir: true,
        ..DriveSeams::default()
    };
    let first = drive(&fixture, &seams, 2);
    assert!(
        matches!(
            first.progress.first(),
            Some(Ok(Progress::Answered { key, declined: false, .. })) if *key == repair
        ),
        "the resume's first step ingests the answer left on disk under the stop: {:?}",
        first
            .progress
            .iter()
            .map(progress_shape)
            .collect::<Vec<_>>()
    );
    let (resumed, log) = replayed_with_events(&fixture);
    assert_eq!(answers_of(&log, repair).len(), 1, "ingested exactly once");
    assert_eq!(
        resumed.epoch().map(|epoch| epoch.0),
        Some(1),
        "in the resumed epoch, not the stopped one"
    );
    assert!(
        resumed.budget_stop().is_none(),
        "the resume cleared the stop"
    );
    assert!(
        resumed
            .open_questions()
            .is_none_or(|open| !open.contains_key(&question.id)),
        "the ingestion closes the question"
    );
    assert_eq!(
        std::fs::read(&published).expect("retained"),
        bytes,
        "R21: the answer file is retained byte for byte after its ingestion"
    );

    let second = drive(&fixture, &seams, 2);
    assert!(
        second
            .progress
            .iter()
            .all(|step| !matches!(step, Ok(Progress::Answered { .. }))),
        "the file names a closed question and is not ingested again: {:?}",
        second
            .progress
            .iter()
            .map(progress_shape)
            .collect::<Vec<_>>()
    );
    let (_, log) = replayed_with_events(&fixture);
    assert_eq!(
        answers_of(&log, repair).len(),
        1,
        "still exactly one `question_answered` for the repair"
    );
    assert_eq!(
        std::fs::read(&published).expect("retained"),
        bytes,
        "and the file is untouched"
    );
    assert_replays_twice_equal(&fixture, "answers-stopped-epoch");
}
