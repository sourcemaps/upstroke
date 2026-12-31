#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

fn process_local_of(
    run: &crate::engine::topology::run::TopologyRun,
    public: &Path,
) -> ProcessLocal {
    ProcessLocal {
        invocations_balanced: run.invocations_balance(),
        entitlements_held: run.entitlements_held(),
        run_lock_held: rundir::is_running(public),
        cleanup_hold_observed: rundir::observe_cleanup_hold(public, &mut crate::rundir::NoHooks),
    }
}

fn process_local_after(public: &Path, last: (bool, u32)) -> ProcessLocal {
    let _ = wait_for_cleanup_hold_release(public);
    ProcessLocal {
        invocations_balanced: last.0,
        entitlements_held: last.1,
        run_lock_held: rundir::is_running(public),
        cleanup_hold_observed: rundir::observe_cleanup_hold(public, &mut crate::rundir::NoHooks),
    }
}

fn last_process_facts(run: &crate::engine::topology::run::TopologyRun) -> (bool, u32) {
    (run.invocations_balance(), run.entitlements_held())
}

fn observe_live(
    fixture: &Fixture,
    run: &crate::engine::topology::run::TopologyRun,
    released: &[String],
    store: &[String],
) -> Ledger {
    ledger::observe(
        run.fold(),
        run.events(),
        &ledger_inventory(fixture, run.fold(), released, store),
        &process_local_of(run, &fixture.public()),
    )
}

fn observe_after_drop(
    fixture: &Fixture,
    released: &[String],
    store_before: &[String],
    last: (bool, u32),
) -> Ledger {
    let (fold, events) = replayed_with_events(fixture);
    ledger::observe(
        &fold,
        &events,
        &ledger_inventory(fixture, &fold, released, store_before),
        &process_local_after(&fixture.public(), last),
    )
}

#[track_caller]
fn fact_of(observed: &Ledger, row: Row) -> Fact {
    observed
        .fact(row)
        .unwrap_or_else(|| panic!("{row} is observed"))
}

#[track_caller]
fn assert_ledger(before: &Ledger, after: &Ledger, outcome: LedgerOutcome, tag: &str) {
    let record = ledger::record(before, after, outcome);
    if let Ok(dir) = crate::util::test_ambient::env_var("UPSTROKE_LEDGER_EXPORT") {
        crate::workspace_manager::fixture::write_file(
            &PathBuf::from(dir).join(format!("{tag}.md")),
            record.render().as_bytes(),
        );
    }
    let disagreements = ledger::check(before, after, outcome);
    assert!(
        disagreements.is_empty(),
        "{tag}: the {outcome:?} outcome equation does not hold:\n{disagreements:#?}\n\n{}",
        record.render()
    );
}

fn tree_of(root: &Path) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            out.push(
                path.strip_prefix(root)
                    .unwrap_or(&path)
                    .display()
                    .to_string(),
            );
            if path.is_dir() && !path.join(".git").exists() {
                walk(root, &path, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

pub(super) fn run_the_ledger_balances_at_complete() {
    use crate::engine::topology::select::Ceiling;
    use crate::workspace_manager::fixture::git;

    let fixture = Fixture::build(
        "ledger-complete",
        Damage {
            two_tasks: true,
            beta_depends_on_alpha: true,
            ..Damage::default()
        },
    );
    git(
        &fixture.repo_root,
        &[
            "update-ref",
            fixture.started.integration_ref.as_str(),
            fixture.base_sha.as_str(),
        ],
    );
    let answer_files = PlantedAnswerFiles::plant(&fixture);
    let harness = harness();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::new();
    let (shapes, before, released, store, orphan, last) = with_live_run_hooked_runner(
        &fixture,
        &harness,
        Ceiling::unlimited(),
        &adapters,
        &RecordingRunner::editing_per_task(),
        |run, seams, hooks| {
            let mut shapes = Vec::new();
            for _ in 0..4 {
                shapes.push(progress_shape(&run.step(seams, hooks)));
            }
            let orphan = plant_unreachable_object(&fixture, "complete");
            let released = referenced_objects(&fixture);
            let store = store_objects(&fixture.repo_root);
            let before = observe_live(&fixture, run, &released, &store);
            shapes.push(progress_shape(&run.step(seams, hooks)));
            (
                shapes,
                before,
                released,
                store,
                orphan,
                last_process_facts(run),
            )
        },
    );
    assert_eq!(
        shapes,
        vec![
            "settled(k0, true)",
            "integrated(k0, s0)",
            "settled(k1, true)",
            "integrated(k1, s1)",
            "finished(Complete, 0, true, true)",
        ]
    );
    let after = observe_after_drop(&fixture, &released, &store, last);
    assert_ledger(&before, &after, LedgerOutcome::Complete, "ledger-complete");
    answer_files.assert_untouched("ledger-complete");
    for part in ["answer_files", "partial_files"] {
        assert_eq!(
            after
                .observation(Row::R21)
                .and_then(|observation| observation.part(part)),
            Some(Fact::Present(1)),
            "{part}: the planted answer files are observed, and retained, at Complete"
        );
    }
    assert!(
        fixture.manager().object_exists(&orphan).expect("cat-file"),
        "the already-unreachable object survived finalization untouched"
    );
    assert!(
        store.contains(&orphan) && store.len() >= 3,
        "the store listing the ledger compared against held the orphan: {}",
        store.len()
    );
    assert_eq!(
        fact_of(&before, Row::R11),
        Fact::Present(2),
        "both candidates refs stood until finalization"
    );
    assert_eq!(
        fact_of(&after, Row::R11),
        Fact::Absent,
        "and Complete pruned them"
    );
    assert!(
        released.len() >= 2,
        "the pruned refs released their commits to Git: {released:?}"
    );
    assert_eq!(
        fact_of(&after, Row::R27),
        Fact::Balanced,
        "and every one of them is still in the store"
    );
    assert_eq!(fact_of(&after, Row::R6), Fact::Zero);
    assert_eq!(fact_of(&after, Row::R15), Fact::Zero);
    assert_eq!(fact_of(&after, Row::R18), Fact::Absent);
}

pub(super) fn run_the_ledger_balances_at_parked() {
    use crate::engine::topology::select::Ceiling;

    let fixture = Fixture::two_tasks("ledger-parked");
    let alpha = plant_queued_candidate(&fixture);
    let harness = harness();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::asking();
    let (shapes, before, released, store, last) = with_live_run(
        &fixture,
        &harness,
        Ceiling::unlimited(),
        &adapters,
        |run, seams, hooks| {
            let mut shapes = vec![
                progress_shape(&run.step(seams, hooks)),
                progress_shape(&run.step(seams, hooks)),
            ];
            plant_unreachable_object(&fixture, "parked");
            let released = referenced_objects(&fixture);
            let store = store_objects(&fixture.repo_root);
            let before = observe_live(&fixture, run, &released, &store);
            shapes.push(progress_shape(&run.step(seams, hooks)));
            (shapes, before, released, store, last_process_facts(run))
        },
    );
    assert_eq!(
        shapes,
        vec![
            "integrated(k0, s0)",
            "settled(k1, false)",
            "finished(Parked, 0, true, true)",
        ],
        "execution root: {:?}",
        tree_of(fixture.manager().execution_root())
    );
    let after = observe_after_drop(&fixture, &released, &store, last);
    assert_ledger(&before, &after, LedgerOutcome::Parked, "ledger-parked");
    assert_eq!(
        fact_of(&after, Row::R15),
        Fact::Held(1),
        "beta's question is open"
    );
    assert_eq!(
        fact_of(&after, Row::R11),
        Fact::Present(1),
        "alpha's candidates ref is retained"
    );
    assert_eq!(
        ref_target(&fixture, alpha.candidate.candidate_ref.as_str()),
        Some(alpha.commit.as_str().to_owned())
    );
    assert_eq!(
        fact_of(&after, Row::R6),
        Fact::Zero,
        "alpha's queue position was consumed by `task_merged`"
    );
    assert_eq!(fact_of(&after, Row::R9), Fact::Absent);
    assert_eq!(fact_of(&after, Row::R18), Fact::Absent);
}

pub(super) fn run_the_ledger_balances_at_halted() {
    let options =
        crate::engine::coordinator::topology_question_options(crate::ir::QuestionKind::Clarify);
    let fixture = Fixture::two_tasks("ledger-halted");
    let (candidate, _, pin) = plant_stale_verification(&fixture);
    append_events(
        &fixture,
        &[TopologyEventBody::MergeVerificationUnavailable {
            data: crate::topology::events::MergeVerificationUnavailable {
                sequence: crate::topology::events::SequenceId(1),
                cause: crate::topology::events::UnavailableCause::HumanRequired {
                    verdict: "a person must decide this integration".to_owned(),
                },
                outcome: crate::topology::events::UnavailableOutcome::Parked {
                    question: crate::topology::events::FrozenQuestion {
                        id: crate::ir::QuestionId("q-ledger-halted".to_owned()),
                        key: ALPHA,
                        kind: crate::ir::QuestionKind::Clarify,
                        context: "integration verification needs a person".to_owned(),
                        options,
                    },
                },
                reviews: Vec::new(),
            },
        }],
    );
    let mut before = None;
    let mut released = Vec::new();
    let mut store = Vec::new();
    let mut last = (false, 0);
    let driven = drive_observing(
        &fixture,
        &DriveSeams {
            answer: Some(crate::ir::Answer::Declined),
            answer_delivery: AnswerDelivery::Blocking,
            halts_run: true,
            ..DriveSeams::default()
        },
        2,
        &RecordingRunner::editing(),
        &mut |step, run| {
            if step == 1 {
                plant_unreachable_object(&fixture, "halted");
                released = referenced_objects(&fixture);
                store = store_objects(&fixture.repo_root);
                before = Some(observe_live(&fixture, run, &released, &store));
            }
            last = last_process_facts(run);
        },
    );
    let shapes: Vec<String> = driven.progress.iter().map(progress_shape).collect();
    assert_eq!(
        shapes,
        vec![
            "answered(k0, declined true)",
            "finished(Halted, 0, true, true)"
        ]
    );
    let before = before.expect("observed after the decline");
    let after = observe_after_drop(&fixture, &released, &store, last);
    assert_ledger(&before, &after, LedgerOutcome::Halted, "ledger-halted");
    assert_eq!(
        fact_of(&after, Row::R11),
        Fact::Present(2),
        "Halted retains the candidates refs for forensics: the parked candidate's and the \
         published beta's"
    );
    assert_eq!(
        ref_target(&fixture, candidate.candidate_ref.as_str()).as_deref(),
        Some(candidate.commit_sha.as_str())
    );
    assert_eq!(
        fact_of(&after, Row::R6),
        Fact::Zero,
        "the declined park consumed the queue position"
    );
    assert_eq!(fact_of(&after, Row::R15), Fact::Zero, "and the question");
    assert_eq!(
        fact_of(&before, Row::R12),
        Fact::Absent,
        "the planted terminal's proposal pin was pruned by the resume, at the recorded \
         proposal, before the loop ran (R12: pruned at the Parked terminal)"
    );
    assert_eq!(fact_of(&after, Row::R12), Fact::Absent);
    assert!(ref_target(&fixture, pin.as_str()).is_none());
    assert_eq!(
        fact_of(&before, Row::R10),
        Fact::Absent,
        "and so was its staging worktree"
    );
    assert_eq!(fact_of(&after, Row::R10), Fact::Absent);
}

pub(super) fn run_the_ledger_balances_at_budget_exceeded() {
    use crate::engine::topology::select::Ceiling;
    use crate::workspace_manager::fixture::git;

    let fixture = Fixture::build(
        "ledger-budget",
        Damage {
            two_tasks: true,
            extra: vec![
                dispatched(),
                attempt_started(1),
                attempt_finished(
                    1,
                    AttemptSettlement::Closed {
                        transition: SettlementTransition::Retry,
                        lease: LeaseDisposition::PredictedReleased,
                    },
                ),
            ],
            ..Damage::default()
        },
    );
    let beta = plant_queued_beta(&fixture);
    git(
        &fixture.repo_root,
        &[
            "update-ref",
            fixture.started.integration_ref.as_str(),
            fixture.base_sha.as_str(),
        ],
    );
    let harness = harness();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::new();
    let (shapes, before, released, store, last) = with_live_run(
        &fixture,
        &harness,
        Ceiling {
            run_usd: Some(0.000_001),
            task_usd: None,
        },
        &adapters,
        |run, seams, hooks| {
            let mut shapes = vec![progress_shape(&run.step(seams, hooks))];
            plant_unreachable_object(&fixture, "budget");
            let released = referenced_objects(&fixture);
            let store = store_objects(&fixture.repo_root);
            let before = observe_live(&fixture, run, &released, &store);
            shapes.push(progress_shape(&run.step(seams, hooks)));
            (shapes, before, released, store, last_process_facts(run))
        },
    );
    assert_eq!(shapes[0], "BudgetExceeded", "{shapes:?}");
    assert!(
        shapes[1].starts_with("finished(BudgetExceeded, "),
        "{shapes:?}"
    );
    let after = observe_after_drop(&fixture, &released, &store, last);
    assert_ledger(
        &before,
        &after,
        LedgerOutcome::BudgetExceeded,
        "ledger-budget-exceeded",
    );
    assert_eq!(
        fact_of(&after, Row::R6),
        Fact::Held(1),
        "beta's queue position is resumably open"
    );
    assert_eq!(
        fact_of(&after, Row::R7),
        Fact::Held(1),
        "and its candidate lease"
    );
    assert_eq!(
        fact_of(&after, Row::R11),
        Fact::Present(1),
        "and its candidates ref"
    );
    assert_eq!(
        ref_target(&fixture, beta.candidate_ref.as_str()).as_deref(),
        Some(beta.commit_sha.as_str())
    );
    assert_eq!(
        fact_of(&after, Row::R23),
        Fact::Absent,
        "the candidate-prepared pin is pruned"
    );
    assert_eq!(fact_of(&after, Row::R5), Fact::Zero);
    assert_eq!(fact_of(&after, Row::R18), Fact::Absent);
}

struct ArmedAppendError {
    events: ArmedAppendEvents,
    rest: HarnessTopologyHooks,
}

struct ArmedAppendEvents {
    inner: crate::events::log::HarnessEventHooks,
    countdown: Arc<AtomicU32>,
    fired: Arc<AtomicU32>,
}

impl ArmedAppendError {
    fn new(
        harness: &Arc<Mutex<HookHarness>>,
        countdown: &Arc<AtomicU32>,
        fired: &Arc<AtomicU32>,
    ) -> Self {
        Self {
            events: ArmedAppendEvents {
                inner: crate::events::log::HarnessEventHooks::new(Arc::clone(harness)),
                countdown: Arc::clone(countdown),
                fired: Arc::clone(fired),
            },
            rest: HarnessTopologyHooks::new(Arc::clone(harness)),
        }
    }
}

impl crate::events::log::EventHooks for ArmedAppendEvents {
    fn phase(&mut self, site: EventSite, phase: HookPhase) {
        self.inner.phase(site, phase);
    }

    fn point(&mut self, site: EventSite, point: SubEffectPoint, mode: InjectionMode) -> Injection {
        if matches!(site, EventSite::Append)
            && matches!(point, SubEffectPoint::Written)
            && matches!(mode, InjectionMode::ErrorReturn)
        {
            let remaining = self.countdown.load(Ordering::SeqCst);
            if remaining > 0 {
                self.countdown.store(remaining - 1, Ordering::SeqCst);
                if remaining == 1 {
                    self.fired.fetch_add(1, Ordering::SeqCst);
                    return Injection::Error;
                }
            }
        }
        self.inner.point(site, point, mode)
    }

    fn written_kill_shape(&mut self, site: EventSite) -> crate::events::log::WrittenShape {
        self.inner.written_kill_shape(site)
    }

    fn durability_ledger(&self) -> crate::util::DurabilityLedger {
        self.inner.durability_ledger()
    }

    fn synced(&mut self, record: &crate::events::log::SyncRecord) {
        self.inner.synced(record);
    }
}

impl TopologyHooks for ArmedAppendError {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        self.rest.effects()
    }

    fn rundir(&mut self) -> &mut dyn crate::rundir::RunDirHooks {
        self.rest.rundir()
    }

    fn events(&mut self) -> &mut dyn crate::events::log::EventHooks {
        &mut self.events
    }

    fn container(&mut self) -> &mut dyn crate::runner::container::ContainerHooks {
        self.rest.container()
    }

    fn spawn(&mut self) -> &mut dyn crate::agent::proc::SpawnHooks {
        self.rest.spawn()
    }
}

pub(super) fn run_the_ledger_is_resumably_open_when_no_run_finished_and_balances_after_the_resume()
{
    use crate::engine::topology::select::Ceiling;

    let fixture = Fixture::two_tasks("ledger-no-run-finished");
    plant_queued_candidate(&fixture);
    let harness = harness();
    let countdown = Arc::new(AtomicU32::new(0));
    let fired = Arc::new(AtomicU32::new(0));
    let mut hooks = ArmedAppendError::new(&harness, &countdown, &fired);
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::new();
    let (first, error, before, released, store, last) = with_live_run_hooked(
        &fixture,
        &mut hooks,
        Ceiling::unlimited(),
        &adapters,
        |run, seams, hooks| {
            let first = progress_shape(&run.step(seams, hooks));
            plant_unreachable_object(&fixture, "no-run-finished");
            countdown.store(3, Ordering::SeqCst);
            let error = run
                .step(seams, hooks)
                .expect_err("the append-error protocol ends the command");
            assert!(run.fold().is_poisoned(), "the fold is poisoned");
            let released = referenced_objects(&fixture);
            let store = store_objects(&fixture.repo_root);
            let before = observe_live(&fixture, run, &released, &store);
            (
                first,
                error.to_string(),
                before,
                released,
                store,
                last_process_facts(run),
            )
        },
    );
    assert_eq!(first, "integrated(k0, s0)");
    assert_eq!(
        fired.load(Ordering::SeqCst),
        1,
        "the armed append errored once"
    );
    assert!(error.contains("does not contain the line"), "{error}");
    let kinds = durable_kinds(&fixture);
    assert_eq!(
        kinds.last().map(String::as_str),
        Some("attempt_started"),
        "the surviving prefix ends inside beta's attempt: {kinds:?}"
    );
    let observed = observe_after_drop(&fixture, &released, &store, last);
    assert_eq!(
        fact_of(&before, Row::R17),
        Fact::Present(1),
        "the live observation saw the lock held"
    );
    assert_ne!(
        before, observed,
        "the two observations are independent: the lock and the process-local rows differ"
    );
    assert_ledger(
        &before,
        &observed,
        LedgerOutcome::NoRunFinished,
        "ledger-no-run-finished",
    );
    assert_eq!(
        fact_of(&observed, Row::R1),
        Fact::Held(1),
        "beta's in-flight generation holds the pipeline"
    );
    assert_eq!(
        fact_of(&observed, Row::R9),
        Fact::Present(1),
        "its worktree and intent stand"
    );
    assert_eq!(fact_of(&observed, Row::R18), Fact::Present(1));
    assert_eq!(fact_of(&observed, Row::R11), Fact::Present(1));
    assert_eq!(
        fact_of(&observed, Row::R17),
        Fact::Absent,
        "the lock went with the process"
    );
    assert_eq!(
        last,
        (true, 0),
        "the protocol settled every invocation and cancelled the reservation"
    );

    let mut before = observed.clone();
    let mut released = released;
    let mut store = store;
    let mut last = last;
    let driven = drive_observing(
        &fixture,
        &DriveSeams::default(),
        4,
        &RecordingRunner::editing_per_task(),
        &mut |_, run| {
            if run.fold().finished().is_none() {
                released = referenced_objects(&fixture);
                store = store_objects(&fixture.repo_root);
                before = observe_live(&fixture, run, &released, &store);
            }
            last = last_process_facts(run);
        },
    );
    let shapes: Vec<String> = driven.progress.iter().map(progress_shape).collect();
    assert_eq!(
        shapes,
        vec![
            "settled(k1, true)",
            "integrated(k1, s1)",
            "finished(Complete, 0, true, true)",
            "refused(finished)",
        ],
        "the resume settles the interrupted attempt and the run completes"
    );
    let after = observe_after_drop(&fixture, &released, &store, last);
    assert_ledger(
        &before,
        &after,
        LedgerOutcome::Complete,
        "ledger-no-run-finished-then-complete",
    );
    assert_eq!(fact_of(&after, Row::R1), Fact::Zero);
    assert_eq!(fact_of(&after, Row::R9), Fact::Absent);
    assert_eq!(fact_of(&after, Row::R11), Fact::Absent);
}
