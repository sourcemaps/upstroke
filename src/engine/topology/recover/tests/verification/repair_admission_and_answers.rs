#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_an_over_limit_repair_spends_nothing_until_its_answer_activates_it() {
    let fixture = Fixture::build(
        "over-limit-waits",
        Damage {
            two_tasks: true,
            no_automatic_repairs: true,
            ..Damage::default()
        },
    );
    let (_rejection, repair) = plant_over_limit_repair(&fixture);
    let kinds_before = durable_kinds(&fixture);

    let driven = drive(&fixture, &DriveSeams::default(), 2);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Finished {
                outcome: RunOutcome::Parked,
                closed: 0,
                ..
            }))
        ),
        "an over-limit repair is `AwaitingInput`; the hard block asks its one question, nobody \
         answers, and the loop falls through to run-end closure, which ends the run parked with \
         nothing to spend on: {:?}",
        driven.progress
    );
    assert!(
        matches!(driven.progress.get(1), Some(Err(error)) if error.to_string().contains("already finished as `parked`")),
        "a step after the end is refused at the checkpoint, before any append: {:?}",
        driven.progress
    );
    assert_eq!(
        durable_kinds(&fixture),
        {
            let mut expected = kinds_before;
            expected.push("run_resumed".to_owned());
            expected.push("run_finished".to_owned());
            expected
        },
        "beyond the resume's own `run_resumed` and the parked end, nothing was appended while \
         the question stood: no dispatch, no attempt, no spend"
    );
    assert!(
        driven.runs.is_empty(),
        "no process ran for a repair a person has not approved: {:?}",
        driven.runs
    );
    assert!(
        (driven.spend_after - driven.spend_before).abs() < 1e-9,
        "and no spend was recorded"
    );
    let fold = replayed(&fixture);
    assert_eq!(fold.task_state(repair), Some(TaskState::AwaitingInput));
    assert_eq!(fold.task_state(ALPHA), Some(TaskState::AwaitingRepair));
}

pub(super) fn run_a_repair_admission_answer_activates_the_repair_which_materializes_and_merges_through_the_queue()
 {
    for delivery in [AnswerDelivery::Polled, AnswerDelivery::Blocking] {
        admission_answer_activates_the_repair(delivery);
    }
}

/// The whole of a repair's life at the loop, with the admission answer
/// arriving by one path only: polled before the step, or resolved at the
/// hard block. Each path activates on its own, so neither can hide the
/// other's absence.
fn admission_answer_activates_the_repair(delivery: AnswerDelivery) {
    let fixture = Fixture::build(
        &format!("repair-admission-answer-{delivery:?}"),
        Damage {
            two_tasks: true,
            no_automatic_repairs: true,
            ..Damage::default()
        },
    );
    let (rejection, repair) = plant_over_limit_repair(&fixture);
    let candidate = rejection.candidate.clone();
    let question_options = rejection
        .repair
        .admission
        .question()
        .expect("a human admission carries its question")
        .options
        .clone();
    let head_before =
        ref_target(&fixture, fixture.started.integration_ref.as_str()).expect("the ref exists");

    let driven = drive(
        &fixture,
        &DriveSeams {
            answer: Some(crate::ir::Answer::Answered {
                text: question_options[0].clone(),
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
        "step 1 ingests the over-limit activation: {:?}",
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
        "step 2 dispatches the activated repair, materializes its source candidate and runs its \
         first attempt through to a candidate: {:?}",
        driven.progress
    );
    assert!(
        matches!(
            driven.progress.get(2),
            Some(Ok(Progress::Integrated {
                key,
                sequence: crate::topology::events::SequenceId(2),
                ..
            })) if *key == repair
        ),
        "step 3 integrates the lineage candidate through the same queue: {:?}",
        driven.progress
    );

    let kinds: Vec<&str> = driven.log.iter().map(|event| event.body.kind()).collect();
    let position = |kind: &str| {
        kinds
            .iter()
            .rposition(|seen| *seen == kind)
            .unwrap_or_else(|| panic!("`{kind}` is not in the log: {kinds:?}"))
    };
    assert!(
        position("question_answered") < position("task_dispatched"),
        "`question_answered` before dispatch of an activated repair \
         (`side_effect_vs_event_ordering`): {kinds:?}"
    );

    let dispatched = driven
        .log
        .iter()
        .find_map(|event| match &event.body {
            TopologyEventBody::TaskDispatched { data } if data.key == repair => Some(data),
            _ => None,
        })
        .expect("the repair was dispatched");
    assert_eq!(
        dispatched.lease,
        LeaseGrant::InheritedLineage { root: ALPHA },
        "a repair executes inside its root's lineage lease"
    );
    assert_eq!(
        dispatched.source_candidate.as_ref(),
        Some(&candidate),
        "and records the rejected candidate as the source it was materialized from"
    );
    assert_eq!(
        dispatched.base_sha.0, head_before,
        "at the integration head current at its actual dispatch"
    );

    let started = driven
        .log
        .iter()
        .find_map(|event| match &event.body {
            TopologyEventBody::AttemptStarted { data } if data.key == repair => Some(data),
            _ => None,
        })
        .expect("the repair's attempt started");
    assert_eq!(
        started.materialization_observed,
        Some(crate::topology::events::Materialization::Clean),
        "the candidate's change applied cleanly onto the moved head, and the observation is \
         recorded before the spawn"
    );
    assert_eq!(started.resume_session, None, "a first attempt, not a retry");

    let prepared = driven
        .log
        .iter()
        .find_map(|event| match &event.body {
            TopologyEventBody::CandidatePrepared { data } if data.key == repair => Some(data),
            _ => None,
        })
        .expect("the repair's candidate was prepared");
    assert!(
        matches!(
            &prepared.lease_effect,
            crate::topology::events::CandidateLeaseEffect::WidensLineage { root, .. } if *root == ALPHA
        ),
        "a lineage member's candidate widens its lineage and takes no lease of its own: {:?}",
        prepared.lease_effect
    );

    let merged = driven
        .log
        .iter()
        .find_map(|event| match &event.body {
            TopologyEventBody::MergePrepared { data } if data.key == repair => Some(data),
            _ => None,
        })
        .expect("the lineage candidate was published");
    assert_eq!(
        merged.disposition,
        crate::topology::events::PreparedDisposition::Fast,
        "the repair's base is the head it merges onto, so the publication is exact-base"
    );
    assert_eq!(
        merged.satisfies,
        vec![ALPHA, repair],
        "`satisfies` is the canonical ordered closure: the root and its repair"
    );
    let task_merged = driven
        .log
        .iter()
        .find_map(|event| match &event.body {
            TopologyEventBody::TaskMerged { data }
                if data.sequence == crate::topology::events::SequenceId(2) =>
            {
                Some(data)
            }
            _ => None,
        })
        .expect("task_merged");
    assert_eq!(
        task_merged.lease_release,
        crate::topology::events::MergeLeaseRelease::Lineage { root: ALPHA },
        "the publication that settles the root releases the lineage lease"
    );

    let fold = replayed(&fixture);
    assert_eq!(fold.task_state(ALPHA), Some(TaskState::Merged));
    assert_eq!(fold.task_state(repair), Some(TaskState::Merged));
    assert!(
        !fold.leases().expect("started").any_candidate_or_lineage(),
        "no lineage lease survives the publication"
    );
    assert!(fold.queue().expect("started").is_empty());
    assert!(!driven.transaction_open);
    assert_eq!(driven.pipeline_held, 0);
    assert_eq!(driven.entitlements_held, 0);
    assert!(driven.invocations_balance);
    assert!(
        ref_target(&fixture, candidate.candidate_ref.as_str()).is_some(),
        "R11: the rejected candidate's candidates ref is never pruned while the run can resume"
    );
    assert_eq!(
        ref_target(&fixture, fixture.started.integration_ref.as_str()).as_deref(),
        Some(merged.proposed_sha.as_str()),
        "the integration ref is at the lineage candidate the publication named"
    );

    // What the worker saw and what was published, as bytes against the
    // commits, never as SHAs against each other: PR #249's refusals review
    // (M6) kept the index right and overwrote the checkout, and every SHA
    // oracle stayed green while the corruption was published.
    let blob = |commit: &str, path: &str| {
        String::from_utf8(
            crate::workspace_manager::fixture::git_out(
                &fixture.repo_root,
                &["show", &format!("{commit}:{path}")],
            )
            .stdout,
        )
        .expect("a text fixture file")
    };
    let source_bytes = blob(candidate.commit_sha.as_str(), "candidate.txt");
    let merged_before = blob(&head_before, "other.txt");
    assert_eq!(source_bytes, "the candidate edit\n");
    let worker = driven
        .runs
        .iter()
        .find(|run| run.role == crate::runner::ExecutionRole::Implement)
        .expect("the repair worker was invoked");
    assert_eq!(
        worker.checkout.get("candidate.txt"),
        Some(&source_bytes),
        "the clean materialization hands the worker the protected source's bytes: {:?}",
        worker.checkout
    );
    assert_eq!(
        worker.checkout.get("other.txt"),
        Some(&merged_before),
        "and the content already merged at its base, untouched: {:?}",
        worker.checkout
    );
    assert_eq!(
        blob(merged.proposed_sha.as_str(), "candidate.txt"),
        source_bytes,
        "with this fixture's no-edit worker, publishing the repair preserves the source's bytes"
    );
    assert_eq!(
        blob(merged.proposed_sha.as_str(), "other.txt"),
        merged_before,
        "and the already merged content"
    );
}

/// DESIGN §4 (6): "Questions never stop the runnable frontier", and the
/// loop's first branch: a delivered answer is ingested before any other work
/// is admitted. Beta is genuinely runnable and a halting decline is already
/// delivered — the decline is ingested first, beta never dispatches, and no
/// process runs. PR #249's refusals review showed the admission fixtures
/// could not tell: with nothing else runnable, ingestion removed (M4) or the
/// non-blocking poll replaced by the blocking resolve (M5) both passed,
/// because the hard block delivered the same answer a step later. Here the
/// poll is the only source that answers, and beta is what the step spends
/// on if the poll is skipped.
pub(super) fn run_a_delivered_answer_is_ingested_before_unrelated_runnable_work_dispatches() {
    let fixture = Fixture::build(
        "answer-before-frontier",
        Damage {
            two_tasks: true,
            no_automatic_repairs: true,
            ..Damage::default()
        },
    );
    let alpha = plant_queued_candidate(&fixture);
    let events = TopologyFold::parse_log(&fixture.log_bytes()).expect("events parse");
    let fold = TopologyFold::replay(fixture.inputs(), &events).expect("events replay");
    let paths = PathSet::Prefixes {
        paths: vec![GitPath("candidate.txt".to_owned())],
    };
    let rejection = crate::engine::topology::repair::merge_rejected(
        &fold,
        &FixedIds,
        &alpha.candidate,
        fixture.base_sha.clone(),
        crate::topology::events::SequenceId(0),
        crate::topology::events::RejectionDisposition::Conflict {
            paths: paths.clone(),
        },
        paths,
    )
    .expect("alpha's rejection registers an over-limit repair");
    let repair = rejection.repair.key;
    append_events(
        &fixture,
        &[TopologyEventBody::MergeRejected {
            data: Box::new(rejection),
        }],
    );
    let fold = replayed(&fixture);
    assert!(
        fold.ready(BETA),
        "the unrelated task must really be runnable, or this test proves nothing"
    );
    assert_eq!(fold.task_state(repair), Some(TaskState::AwaitingInput));

    let driven = drive(
        &fixture,
        &DriveSeams {
            answer: Some(crate::ir::Answer::Declined),
            halts_run: true,
            ..DriveSeams::default()
        },
        1,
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
        "an already delivered halting decline is ingested before unrelated work: {:?}",
        driven.progress
    );
    assert!(
        !driven.log.iter().any(|event| matches!(
            &event.body,
            TopologyEventBody::TaskDispatched { data } if data.key == BETA
        )),
        "beta must not dispatch after a delivered halting decline"
    );
    assert!(driven.runs.is_empty(), "no process ran: {:?}", driven.runs);
    assert!(replayed(&fixture).run_is_ending());
}

pub(in super::super) fn answers_of(
    log: &[TopologyEvent],
    key: TaskKey,
) -> Vec<&crate::topology::events::QuestionAnswered4> {
    log.iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::QuestionAnswered { data } if data.key == key => Some(data),
            _ => None,
        })
        .collect()
}

/// A one-off binding activates only through an option the spawn froze: text
/// that names no option is refused before anything is appended.
pub(in super::super) fn run_a_binding_answer_naming_no_frozen_option_is_refused_before_any_append()
{
    let fixture = Fixture::build(
        "one-off-binding-refused",
        Damage {
            two_tasks: true,
            small_only: true,
            ..Damage::default()
        },
    );
    let (_rejection, repair) = plant_rejected_repair(&fixture);
    let kinds_before = durable_kinds(&fixture);
    let driven = drive(
        &fixture,
        &DriveSeams {
            answer: Some(crate::ir::Answer::Answered {
                text: "gpt-5".to_owned(),
            }),
            ..DriveSeams::default()
        },
        1,
    );
    let refusal = match driven.progress.first() {
        Some(Err(error)) => error.to_string(),
        other => panic!("an answer naming no option was not refused: {other:?}"),
    };
    assert!(
        refusal.contains("none of the") && refusal.contains(&format!("task {}", repair.0)),
        "the refusal names the task and the offered options: {refusal}"
    );
    let mut expected = kinds_before;
    expected.push("run_resumed".to_owned());
    assert_eq!(
        durable_kinds(&fixture),
        expected,
        "nothing beyond the resume's own record was appended"
    );
    assert_eq!(
        replayed(&fixture).task_state(repair),
        Some(TaskState::AwaitingInput),
        "the question is still open"
    );
}

const ANSWER_INGEST_KILL_CHILD: &str = "engine::topology::recover::tests::answer_ingest_kill_child";

struct IngestKilledAt {
    inner: rundir::HarnessHooks,
    at: HookPhase,
}

impl rundir::RunDirHooks for IngestKilledAt {
    fn hook(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        let answered = self.inner.hook(site, phase);
        if site == EffectSiteId::Answer(crate::topology::effects::AnswerSite::Ingest)
            && phase == self.at
        {
            // Abort skips Drop, so export the inner hook's history before the kill.
            crate::observations::Exported::new(Arc::clone(self.inner.harness()))
                .carried(Injection::Kill)
        } else {
            answered
        }
    }
}

struct FunnelAnswers {
    dir: PathBuf,
    // The child polls through &self on one thread. Only the harness is shared.
    hooks: std::cell::RefCell<IngestKilledAt>,
}

impl crate::interaction::AnswerSource for FunnelAnswers {
    fn id(&self) -> &'static str {
        "event-log"
    }

    fn resolve(&self, question: &crate::ir::Question) -> Result<crate::ir::Answer, UpstrokeError> {
        self.poll(question)
    }

    fn poll(&self, question: &crate::ir::Question) -> Result<crate::ir::Answer, UpstrokeError> {
        let component = crate::util::filename_component(question.id.as_str());
        // Ingest errors already identify the answer path or the failed hook.
        let answer = rundir::ingest_answer(&self.dir, &component, &mut *self.hooks.borrow_mut())?;
        match answer {
            Some(text) => serde_json::from_str(&text).map_err(|error| UpstrokeError::Parse {
                message: format!("{component}: {error}"),
            }),
            None => Ok(crate::ir::Answer::Unanswered),
        }
    }
}

fn answer_ingest_kill_paths() -> (PathBuf, PathBuf) {
    let repo_root = PathBuf::from(
        crate::util::test_ambient::env_var_os("UPSTROKE_TEST_KILL_REPO")
            .expect("the parent names the repository"),
    );
    let git_dir = PathBuf::from(
        crate::util::test_ambient::env_var_os("UPSTROKE_TEST_KILL_GITDIR")
            .expect("the parent names the git dir"),
    );
    (repo_root, git_dir)
}

pub(in super::super) fn run_answer_ingest_kill_child() {
    use crate::engine::topology::run::{RunSeams, TopologyRun};
    use crate::engine::topology::select::Ceiling;

    let (repo_root, git_dir) = answer_ingest_kill_paths();
    let at = match crate::util::test_ambient::env_var("UPSTROKE_TEST_KILL_PHASE")
        .expect("the parent names the phase")
        .as_str()
    {
        "before" => HookPhase::Before,
        "after" => HookPhase::After,
        other => panic!("`{other}` is not a phase of `Answer.Ingest`"),
    };
    let repo_key = RepoKey::v1(&std::fs::canonicalize(&git_dir).expect("the git dir exists"));
    // Recovery, the answer reader and the pre-abort export share one hook history.
    let harness = harness();
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&harness));
    let runtime = runtime_holding_the_record();
    let liveness = FakeOwnerLiveness::new();
    let view = DisposableDirView::new(ContainerTrace::default());
    let incarnation = IncarnationId(RESUMER.to_owned());
    let today = container_selection();
    let root = RootDerived::derive_with(&repo_root, RUN_ID, None, TOPOLOGY_SCHEMA)
        .expect("(a0) derives in the child");
    let private_root = root.private_root().to_path_buf();
    let manager = crate::workspace_manager::WorkspaceManager::derive(
        &repo_root,
        &private_root,
        RUN_ID,
        RESUMER,
    )
    .expect("the child's repository and private root are real directories");
    let inputs = FrozenInputs {
        plan: plan_with(true),
        normalized_plan_digest: "sha256:aaaa".to_owned(),
    };
    let mut warnings = Vec::new();
    let (_recovered, handle) = run_recovery_order(
        root,
        &ResumeSeams {
            repo_root: &repo_root,
            worktree_git_dir: &git_dir,
            repo_key: &repo_key,
            incarnation: &incarnation,
            // The recovery seams and the resumed run each own their frozen inputs.
            inputs: inputs.clone(),
            today: &today,
            runtime: &runtime,
            liveness: &liveness,
            view: &view,
            preflight: &AlwaysCertifies,
            refs: &manager,
            manager: &manager,
            clock: &Frozen,
        },
        &mut hooks,
        &mut warnings,
    )
    .expect("the child resumes the planted run");
    let mut run = TopologyRun::resumed(handle, inputs, Ceiling::unlimited());
    let sleeper = RecordingSleeper::default();
    let runner = RecordingRunner::default();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::new();
    let paths = crate::rundir::RunPaths::with_private_root(&repo_root, RUN_ID, &private_root);
    let plans = crate::engine::assembly::FrozenPlans {
        adapters: &adapters,
        paths: &paths,
        gates: &[],
        pools: &[],
        caps: &[],
        worker_timeout: Duration::from_secs(300),
        decisions: &[],
    };
    let answers = FunnelAnswers {
        dir: paths.answers(),
        hooks: std::cell::RefCell::new(IngestKilledAt {
            inner: rundir::HarnessHooks::new(Arc::clone(&harness)),
            at,
        }),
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
        answers: &answers,
        ids: &FixedIds,
        halts_run: false,
    };
    let stepped = run.step(&seams, &mut hooks);
    panic!(
        "the kill at `Answer.Ingest` ({at}) did not take this process: {:?}",
        stepped.map(|_| ())
    );
}

pub(in super::super) fn a_kill_at_the_answer_ingestion_converges_on_the_next_incarnation(
    phase: HookPhase,
    tag: &str,
) {
    use crate::engine::topology::scaffold::KILL_CHILD_BOUND;
    use crate::topology::effects::{AnswerSite, EntryPhase, ResumeAction};
    use crate::workspace_manager::fixture::{died_by_abort, run_kill_child_within};

    let fixture = Fixture::build(
        tag,
        Damage {
            two_tasks: true,
            no_automatic_repairs: true,
            ..Damage::default()
        },
    );
    let (rejection, repair) = plant_over_limit_repair(&fixture);
    // Snapshot the planted question across the kill. The staged answer owns
    // its option text and the log check needs the original question ID.
    let question = rejection
        .repair
        .admission
        .question()
        .expect("a human admission carries its question")
        .clone();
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
    let published = paths.answers().join(format!("{component}.json"));
    let answer_bytes = std::fs::read(&published).expect("the published answer");
    let before = fixture.log_bytes();
    let events_before = TopologyFold::parse_log(&before)
        .expect("the planted log parses")
        .len();

    let Some(status) = run_kill_child_within(
        ANSWER_INGEST_KILL_CHILD,
        &[
            ("UPSTROKE_TEST_KILL_REPO", fixture.repo_root.as_os_str()),
            ("UPSTROKE_TEST_KILL_GITDIR", fixture.git_dir.as_os_str()),
            (
                "UPSTROKE_TEST_KILL_PHASE",
                std::ffi::OsStr::new(&phase.to_string()),
            ),
        ],
        KILL_CHILD_BOUND,
    ) else {
        panic!(
            "{tag}: the kill child armed at `Answer.Ingest` ({phase}) did not end within \
             {KILL_CHILD_BOUND:?}, and was killed and reaped"
        );
    };
    assert!(
        died_by_abort(&status),
        "{tag}: the child did not die by the kill at `Answer.Ingest` ({phase}): {status:?}"
    );
    assert!(
        !rundir::is_running(&fixture.public()),
        "{tag}: the run lock went with the dead process"
    );
    let after_kill = fixture.log_bytes();
    assert!(
        after_kill.starts_with(&before),
        "{tag}: the kill rewrote nothing of the planted log"
    );
    let events = TopologyFold::parse_log(&after_kill).expect("the log the kill left parses");
    assert_eq!(
        events
            .iter()
            .skip(events_before)
            .map(|event| event.body.kind())
            .collect::<Vec<_>>(),
        vec!["run_resumed"],
        "{tag}: the durable prefix is the child's resume and nothing after it"
    );
    assert!(
        answers_of(&events, repair).is_empty(),
        "{tag}: no `question_answered` precedes the recovery"
    );
    let site = EffectSiteId::Answer(AnswerSite::Ingest);
    let semantics = site.semantics(match phase {
        HookPhase::Before => EntryPhase::Before,
        HookPhase::After => EntryPhase::After,
        HookPhase::Point { .. } => panic!("the ingestion's coordinates are its two phases"),
    });
    assert!(
        semantics.rows.is_empty(),
        "{tag}: a read-only observation leaves no row holding anything ({:?})",
        semantics.rows
    );
    assert_eq!(
        semantics.action,
        match phase {
            HookPhase::Before => ResumeAction::ResumeUnperformed,
            _ => ResumeAction::RepeatObservation,
        },
        "{tag}: the action the authority tables for `{site}` ({phase})"
    );

    // Keep the history after the read hooks drop to check both phases.
    let observed = harness();
    let mut read_hooks = rundir::HarnessHooks::new(Arc::clone(&observed));
    let read = rundir::ingest_answer(&paths.answers(), &component, &mut read_hooks)
        .expect("the answer file reads")
        .expect("R21: the published answer survives the kill");
    drop(read_hooks);
    assert_eq!(
        read.as_bytes(),
        answer_bytes.as_slice(),
        "{tag}: byte for byte"
    );
    for seen in [HookPhase::Before, HookPhase::After] {
        assert!(
            observed
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .observed(site, seen),
            "{tag}: the surviving file is read through `{site}` ({seen}) under the production \
             adapter"
        );
    }

    let seams = DriveSeams {
        answers_from_run_dir: true,
        ..DriveSeams::default()
    };
    let runner = driven_runner(&seams);
    let mut hooks = HarnessTopologyHooks::new(harness());
    let driven = drive_as(
        &fixture,
        "01KZTCCCCCCCCCCCCCCCCCCCCC",
        &runtime_holding_the_record(),
        &seams,
        2,
        &runner,
        &mut hooks,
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
        "{tag}: the next incarnation's first step ingests the answer the dead one did not: {:?}",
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
        "{tag}: and the activated repair runs: {:?}",
        driven.progress
    );
    let answers = answers_of(&driven.log, repair);
    assert_eq!(
        answers.len(),
        1,
        "{tag}: exactly one `question_answered` across the kill and the recovery"
    );
    assert_eq!(answers[0].question, question.id);
    assert_eq!(answers[0].via, "event-log");
    assert_eq!(
        std::fs::read(&published).expect("R21: the answer file is never pruned"),
        answer_bytes,
        "{tag}: the ingested file is left as it was published"
    );
    let again = drive_as(
        &fixture,
        "01KZTDDDDDDDDDDDDDDDDDDDDD",
        &runtime_holding_the_record(),
        &seams,
        2,
        &driven_runner(&seams),
        &mut HarnessTopologyHooks::new(harness()),
    );
    assert!(
        again
            .progress
            .iter()
            .all(|step| !matches!(step, Ok(Progress::Answered { .. }))),
        "{tag}: a further resume with the file still on disk ingests nothing, because its \
         question is closed: {:?}",
        again
            .progress
            .iter()
            .map(progress_shape)
            .collect::<Vec<_>>()
    );
    assert_eq!(
        answers_of(&again.log, repair).len(),
        1,
        "{tag}: still exactly one `question_answered`"
    );
    assert_eq!(
        std::fs::read(&published).expect("R21: the answer file is never pruned"),
        answer_bytes,
        "{tag}: and the file is untouched"
    );
    let events = TopologyFold::parse_log(&fixture.log_bytes()).expect("parses");
    let once = TopologyFold::replay(fixture.inputs(), &events).expect("replays");
    let twice = TopologyFold::replay(fixture.inputs(), &events).expect("replays again");
    assert_eq!(once.state(), twice.state(), "{tag}: replay twice equal");
}

// On test-linux and test-macos a stale --exact selector exits 0. Require
// a distinct exit code after both byte comparisons.
#[cfg(unix)]
const PATHS_VERIFIED: i32 = 42;

#[cfg(unix)]
#[test]
#[ignore = "spawned by the non-UTF-8 answer-ingestion path test"]
fn answer_ingest_paths_child() {
    use std::os::unix::ffi::OsStrExt;

    let (repo_root, git_dir) = answer_ingest_kill_paths();
    assert_eq!(repo_root.as_os_str().as_bytes(), b"repo-\xff");
    assert_eq!(git_dir.as_os_str().as_bytes(), b"git-\xfe");
    std::process::exit(PATHS_VERIFIED);
}

#[cfg(unix)]
#[test]
fn answer_ingest_kill_paths_preserve_non_utf8_bytes() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let status = crate::workspace_manager::fixture::run_kill_child_within(
        "engine::topology::recover::tests::verification::repair_admission_and_answers::answer_ingest_paths_child",
        &[
            ("UPSTROKE_TEST_KILL_REPO", OsStr::from_bytes(b"repo-\xff")),
            ("UPSTROKE_TEST_KILL_GITDIR", OsStr::from_bytes(b"git-\xfe")),
        ],
        crate::engine::topology::scaffold::KILL_CHILD_BOUND,
    )
    .expect("the answer-ingestion path child finished within the bound");
    assert_eq!(status.code(), Some(PATHS_VERIFIED), "{status:?}");
}
