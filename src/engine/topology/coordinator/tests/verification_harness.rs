#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(in super::super) struct DecliningAtPoll(
    pub(in super::super) std::sync::Arc<std::sync::atomic::AtomicUsize>,
);

impl crate::interaction::AnswerSource for DecliningAtPoll {
    fn id(&self) -> &'static str {
        "declining-at-poll"
    }

    fn resolve(&self, question: &crate::ir::Question) -> Result<crate::ir::Answer, UpstrokeError> {
        self.poll(question)
    }

    fn poll(&self, _question: &crate::ir::Question) -> Result<crate::ir::Answer, UpstrokeError> {
        let armed = self.0.load(std::sync::atomic::Ordering::SeqCst);
        self.0
            .store(armed.saturating_sub(1), std::sync::atomic::Ordering::SeqCst);
        Ok(if armed == 1 {
            crate::ir::Answer::Declined
        } else {
            crate::ir::Answer::Unanswered
        })
    }
}

pub(in super::super) const LINEAGE_CANCELLED: &str =
    "failed this verification's lineage and cancelled it: its pipeline had ended";

pub(in super::super) fn sequence_named(event: &TopologyEvent) -> Option<SequenceId> {
    match &event.body {
        TopologyEventBody::MergeVerificationStarted { data } => Some(data.sequence),
        TopologyEventBody::MergeVerificationUnavailable { data } => Some(data.sequence),
        TopologyEventBody::MergeVerificationInterrupted { data } => Some(data.sequence),
        TopologyEventBody::MergePrepared { data } => Some(data.sequence),
        TopologyEventBody::MergeRejected { data } => Some(data.sequence),
        TopologyEventBody::TaskMerged { data } => Some(data.sequence),
        _ => None,
    }
}

pub(in super::super) fn cancelled_terminal_after(
    events: &[TopologyEvent],
    carrier: usize,
    sequence: SequenceId,
    detail: &str,
) -> usize {
    let kinds = kinds_of(events);
    let naming: Vec<usize> = (carrier..events.len())
        .filter(|index| events.get(*index).and_then(sequence_named) == Some(sequence))
        .collect();
    let [terminal] = naming.as_slice() else {
        panic!(
            "after the lineage failure the log holds exactly one event naming sequence {}, \
             its terminal: {kinds:?}",
            sequence.0
        );
    };
    match events.get(*terminal).map(|event| &event.body) {
        Some(TopologyEventBody::MergeVerificationInterrupted { data }) => assert!(
            data.detail.contains(detail),
            "the cancelled verification's terminal says why it was cancelled: {}",
            data.detail
        ),
        other => panic!(
            "sequence {}'s one event after the lineage failure is its interrupted terminal, \
             not {other:?}",
            sequence.0
        ),
    }
    let opened_later = events
        .get(carrier..*terminal)
        .unwrap_or_default()
        .iter()
        .any(|event| {
            matches!(&event.body,
                TopologyEventBody::MergeVerificationStarted { data } if data.sequence > sequence)
                || matches!(&event.body,
                    TopologyEventBody::MergePrepared { data } if data.sequence > sequence)
                || matches!(&event.body,
                    TopologyEventBody::MergeRejected { data } if data.sequence > sequence)
        });
    assert!(
        !opened_later,
        "no later integration opened before the cancelled verification's terminal: {kinds:?}"
    );
    *terminal
}

pub(in super::super) fn recorded_before_its_terminal(
    events: &[TopologyEvent],
    carrier: usize,
    sequence: SequenceId,
    detail: &str,
) -> (usize, usize) {
    let kinds = kinds_of(events);
    let records: Vec<usize> = events
        .iter()
        .enumerate()
        .filter(|(_, event)| {
            matches!(&event.body,
                TopologyEventBody::MergeVerificationCharged { data } if data.sequence == sequence)
        })
        .map(|(index, _)| index)
        .collect();
    let [record] = records.as_slice() else {
        panic!(
            "the log holds exactly one `merge_verification_charged` for sequence {}: \
             {kinds:?}",
            sequence.0
        );
    };
    let terminal = cancelled_terminal_after(events, carrier, sequence, detail);
    assert!(
        carrier < *record && *record < terminal,
        "the record of the passes the cancelled verification charged follows the lineage \
         failure and precedes its one terminal, `merge_verification_interrupted`: {kinds:?}"
    );
    assert_eq!(
        terminals_of(events, sequence),
        vec!["merge_verification_interrupted"],
        "{kinds:?}"
    );
    (*record, terminal)
}

pub(in super::super) type Carrier =
    fn(&TopologyRun, TaskKey, CandidateRef) -> Vec<TopologyEventBody>;

pub(in super::super) fn cancelling<'r>(
    runner: &'r RecordingRunner,
    plant: Carrier,
    mut after_planting: impl FnMut(&Quiescent<'_>) -> Option<Release> + 'r,
) -> Scheduler<'r> {
    let mut planted: Option<Vec<TopologyEventBody>> = None;
    Scheduler::scripted(
        runner,
        Box::new(move |view: &Quiescent<'_>| {
            if count(view.run.events(), "task_merged") == 0 {
                return released(view, |invocation| attempt_key(invocation) == Some(0));
            }
            let verifying = view
                .live
                .iter()
                .any(|(_, identity)| matches!(identity, Identity::Verification { .. }));
            if verifying && planted.is_none() {
                let source = view
                    .run
                    .fold()
                    .transaction()
                    .map(|open| open.candidate.clone())
                    .expect("beta's candidate is being verified");
                planted = Some(plant(view.run, TaskKey(1), source));
            }
            if let Some(events) = planted.as_mut() {
                if !events.is_empty() {
                    return Some(Release::Append(Box::new(events.remove(0))));
                }
                return after_planting(view);
            }
            released(view, |invocation| attempt_key(invocation) == Some(1)).or_else(|| {
                released(view, |invocation| {
                    matches!(invocation, InvocationId::Sequence { .. })
                })
            })
        }),
    )
}

#[cfg(unix)]
pub(in super::super) fn hand_the_kill_root_off(handoff: &std::path::Path, root: &std::path::Path) {
    use std::os::unix::ffi::OsStrExt as _;
    crate::workspace_manager::fixture::write_file(
        &handoff.join(KILL_HANDOFF),
        root.as_os_str().as_bytes(),
    );
}

#[cfg(windows)]
pub(in super::super) fn hand_the_kill_root_off(handoff: &std::path::Path, root: &std::path::Path) {
    use std::os::windows::ffi::OsStrExt as _;
    let bytes: Vec<u8> = root
        .as_os_str()
        .encode_wide()
        .flat_map(u16::to_le_bytes)
        .collect();
    crate::workspace_manager::fixture::write_file(&handoff.join(KILL_HANDOFF), &bytes);
}

#[derive(Default)]
pub(in super::super) struct GrantLog(pub(in super::super) Vec<InvocationId>);

impl Quiescence for GrantLog {
    fn granted(&mut self, invocation: &InvocationId) {
        self.0.push(invocation.clone());
    }

    fn quiescent(&mut self, _view: &Quiescent<'_>) -> Release {
        Release::Nothing
    }
}

pub(in super::super) type Answer = oneshot::Receiver<Result<(), UpstrokeError>>;

pub(in super::super) fn attempt_identity(key: u32) -> Identity {
    Identity::Attempt {
        key: TaskKey(key),
        generation: GenerationId(0),
        attempt: AttemptNumber(1),
    }
}

pub(in super::super) fn answered(answer: &mut Answer) -> Option<bool> {
    answer.try_recv().ok().map(|result| result.is_ok())
}

pub(in super::super) struct Waiting {
    pub(in super::super) root: InvocationId,
    pub(in super::super) holder: InvocationId,
    pub(in super::super) waiter: InvocationId,
    pub(in super::super) asker: InvocationId,
}

pub(in super::super) struct BehindADecline<T> {
    pub(in super::super) wide: Wide,
    pub(in super::super) ids: Waiting,
    pub(in super::super) granted: Vec<InvocationId>,
    pub(in super::super) root: Answer,
    pub(in super::super) waiter: Answer,
    pub(in super::super) found: T,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum Decline {
    Halting,
    UnderABudgetStop,
}

pub(in super::super) fn with_a_waiter_behind_a_decline<T>(
    tag: &str,
    decline: Decline,
    body: impl FnOnce(&mut Coordinator<'_>, &Waiting) -> T,
) -> BehindADecline<T> {
    let tasks = [
        WideTask::independent("root"),
        WideTask::independent("holder"),
        WideTask::independent("waiter"),
        WideTask::independent("asker"),
    ];
    let mut wide = Wide::started_with(tag, &tasks, 5, WidePlans::default(), holding(&tasks, &[]));
    wide.run
        .limit_slots(SlotLimits::new(1, 1).expect("positive limits"))
        .expect("an empty broker");
    let armed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    wide.env.answers = std::sync::Arc::new(DecliningOnceArmed(std::sync::Arc::clone(&armed)));
    wide.env.halts_run = decline == Decline::Halting;
    let mut hooks = wide.env.hooks();
    let seams = wide.env.seams();
    for key in [TaskKey(0), TaskKey(1), TaskKey(2), TaskKey(3)] {
        crate::engine::topology::run::begin_dispatch(
            &mut crate::engine::topology::run::Stepping {
                run: &mut wide.run,
                seams: &seams,
                hooks: &mut hooks,
            },
            seams.manager,
            key,
            GenerationId(0),
            false,
        )
        .expect("four unrelated attempts start");
    }
    let worker =
        |key| AttemptIdentities::new(TaskKey(key), GenerationId(0), AttemptNumber(1)).worker();
    let ids = Waiting {
        root: worker(0),
        holder: worker(1),
        waiter: worker(2),
        asker: worker(3),
    };
    for (invocation, agent, pool, admission) in [
        (&ids.holder, "a", None, Admission::Granted),
        (&ids.root, "a", Some("p"), Admission::Pending),
        (&ids.waiter, "b", Some("p"), Admission::Pending),
    ] {
        let standing = Standing::of(wide.run.fold(), invocation);
        let pair = SlotPair {
            agent: agent.to_owned(),
            pool: pool.map(str::to_owned),
        };
        assert_eq!(
            wide.run
                .broker_mut()
                .register(&standing, invocation, Some(pair))
                .expect("the identity is open"),
            admission,
            "`{invocation}`"
        );
    }
    let source = CandidateRef {
        key: TaskKey(0),
        generation: GenerationId(0),
        commit_sha: crate::topology::events::CommitSha(wide.env.head(&wide.run)),
        candidate_ref: crate::topology::events::GitRef(
            "refs/upstroke/planted/sibling-source".to_owned(),
        ),
    };
    for event in sibling_parked_on(&wide.run, TaskKey(0), source) {
        wide.run
            .emit(event, &seams, &mut hooks)
            .expect("a fold-valid embedded question");
    }
    armed.store(true, std::sync::atomic::Ordering::SeqCst);
    wide.run
        .ingest_answers(&seams, &mut hooks)
        .expect("the decline is ingested")
        .expect("an answer");
    if decline == Decline::UnderABudgetStop {
        let epoch = wide.run.fold().epoch().expect("started");
        wide.run
            .emit(
                TopologyEventBody::BudgetExceeded {
                    data: crate::topology::events::BudgetExceeded4 {
                        epoch,
                        budget: crate::events::BudgetKind::Run,
                        limit_usd: 0.4,
                        spent_usd: 0.5,
                        key: None,
                    },
                },
                &seams,
                &mut hooks,
            )
            .expect("the fold takes the budget stop after the decline");
    }
    let fold = wide.run.fold();
    assert_eq!(
        (
            fold.run_is_ending(),
            fold.halted_at(),
            fold.budget_stop().is_some()
        ),
        match decline {
            Decline::Halting => (true, Some(TaskKey(4)), false),
            Decline::UnderABudgetStop => (true, None, true),
        },
        "the decline halts the run, or a budget stop follows a decline that does not"
    );

    let pipelines = wide.env.pipelines();
    let (outbox, inbox) = mpsc::unbounded_channel();
    let (injector, injected) = mpsc::unbounded_channel();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .build()
        .expect("a runtime");
    let (root_reply, root) = oneshot::channel();
    let (waiter_reply, waiter) = oneshot::channel();
    let entry = |key, busy, running| Live {
        identity: attempt_identity(key),
        cancel: Cancellation::new(),
        cancelled: false,
        busy,
        running,
        job: None,
    };
    let live = BTreeMap::from([
        (PipelineId(1), entry(0, Busy::Awaiting, None)),
        (PipelineId(2), entry(2, Busy::Awaiting, None)),
        (
            PipelineId(3),
            entry(
                1,
                Busy::Invoking(ids.holder.clone()),
                Some(ids.holder.clone()),
            ),
        ),
        (PipelineId(4), entry(3, Busy::Running, None)),
    ]);
    let replies = BTreeMap::from([
        (ids.root.clone(), (PipelineId(1), root_reply)),
        (ids.waiter.clone(), (PipelineId(2), waiter_reply)),
    ]);
    let mut log = GrantLog::default();
    let found = {
        let mut coordinator = Coordinator {
            run: &mut wide.run,
            seams: &seams,
            hooks: &mut hooks,
            pipelines: &pipelines,
            observer: Some(&mut log),
            leases: Vec::new(),
            live,
            replies,
            gate: SnapshotGate::default(),
            next: 4,
            in_verify: None,
            arrived: None,
            abandoned: None,
            charged: None,
            interrupt: None,
            cancelled_work: closure::Cancelled::none(),
            unresolved: Vec::new(),
            buffer: Vec::new(),
            arrivals: 0,
            deferred: VecDeque::new(),
            wakes: 0,
            ledger: crate::util::DurabilityLedger::off(),
            refusal: None,
            handles: Vec::new(),
            timer: Timer::start(outbox.clone()).expect("the wait timer starts"),
            inbox,
            outbox,
            injected,
            injector: Injector(injector),
            runtime,
        };
        assert!(
            coordinator.live.iter().all(|(pipeline, live)| {
                live.identity.open_in(coordinator.run) == (*pipeline != PipelineId(1))
            }),
            "the decline closed the root's attempt and none of the three unrelated ones"
        );
        body(&mut coordinator, &ids)
    };
    BehindADecline {
        wide,
        ids,
        granted: log.0,
        root,
        waiter,
        found,
    }
}

pub(in super::super) fn grant_sites(
    coordinator: &mut Coordinator<'_>,
    ids: &Waiting,
) -> (Option<bool>, Option<bool>, Option<bool>, u32) {
    let (admit_reply, mut admitted) = oneshot::channel();
    coordinator
        .handle(
            Origin::Pipeline,
            ToCoordinator::Admit {
                pipeline: PipelineId(4),
                invocation: ids.asker.clone(),
                pair: Some(SlotPair {
                    agent: "c".to_owned(),
                    pool: None,
                }),
                reply: admit_reply,
            },
        )
        .expect("an admission is handled");
    let (snapshot_reply, mut snapshot) = oneshot::channel();
    coordinator
        .handle(
            Origin::Pipeline,
            ToCoordinator::SnapshotBegin {
                pipeline: PipelineId(4),
                reply: snapshot_reply,
            },
        )
        .expect("a snapshot request is handled");
    let (waiting_reply, mut waited) = oneshot::channel();
    coordinator.gate.mode = GateMode::Closed;
    coordinator
        .gate
        .waiting
        .push_back((PipelineId(4), waiting_reply));
    coordinator.open_gate();
    coordinator
        .handle(
            Origin::Pipeline,
            ToCoordinator::Ended {
                pipeline: PipelineId(3),
                invocation: ids.holder.clone(),
                end: InvocationEnd::Completed,
            },
        )
        .expect("an end is handled");
    (
        answered(&mut admitted),
        answered(&mut snapshot),
        answered(&mut waited),
        coordinator.gate.live(),
    )
}

pub(in super::super) const PASS_COST: f64 = 0.25;

pub(in super::super) const DUPLICATE_OFFER: &str =
    "offered for a second merge_verification_charged";

pub(in super::super) const RECORD_HANDOFF: &str = "o14-fixture-root";

pub(in super::super) const RECORD_KILL_TAG: &str = "record-kill";

pub(in super::super) const RECORD_KILL_TEMPORARY: &str = "tmp";

pub(in super::super) fn reviewing(verify_reviewers: usize) -> WidePlans {
    WidePlans {
        verify_reviewers,
        ..WidePlans::default()
    }
}

pub(in super::super) fn two() -> [WideTask; 2] {
    [
        WideTask::independent("alpha"),
        WideTask::independent("beta"),
    ]
}

pub(in super::super) fn unlimited() -> crate::engine::topology::select::Ceiling {
    crate::engine::topology::select::Ceiling::unlimited()
}

pub(in super::super) fn answering_two() -> RecordingRunner {
    RecordingRunner::new().answering(wide_responder(&two(), &[]))
}

pub(in super::super) fn charged_records(
    events: &[TopologyEvent],
) -> Vec<(SequenceId, Vec<ReviewRecord>)> {
    events
        .iter()
        .filter(|event| event.body.kind() == "merge_verification_charged")
        .map(|event| {
            let value = serde_json::to_value(event).expect("an event serializes");
            let sequence = value["data"]["sequence"]
                .as_u64()
                .and_then(|sequence| u32::try_from(sequence).ok())
                .map(SequenceId)
                .expect("a record names its sequence");
            let reviews = serde_json::from_value(value["data"]["reviews"].clone())
                .expect("a record carries review records");
            (sequence, reviews)
        })
        .collect()
}

pub(in super::super) fn charged_event(
    sequence: SequenceId,
    reviews: &[ReviewRecord],
) -> TopologyEvent {
    serde_json::from_value(serde_json::json!({
        "ts": "2026-10-08T00:00:00.000Z",
        "event": "merge_verification_charged",
        "data": {"sequence": sequence.0, "reviews": reviews},
    }))
    .expect("the vocabulary has merge_verification_charged")
}

pub(in super::super) fn started_key(events: &[TopologyEvent], sequence: SequenceId) -> TaskKey {
    events
        .iter()
        .find_map(|event| match &event.body {
            TopologyEventBody::MergeVerificationStarted { data } if data.sequence == sequence => {
                Some(data.candidate.key)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("sequence {} has a start", sequence.0))
}

pub(in super::super) fn started_at(events: &[TopologyEvent], sequence: SequenceId) -> usize {
    events
        .iter()
        .position(|event| {
            matches!(&event.body,
                TopologyEventBody::MergeVerificationStarted { data } if data.sequence == sequence)
        })
        .unwrap_or_else(|| panic!("sequence {} has a start", sequence.0))
}

pub(in super::super) fn unrecorded(events: &[TopologyEvent]) -> Vec<TopologyEvent> {
    events
        .iter()
        .filter(|event| event.body.kind() != "merge_verification_charged")
        .cloned()
        .collect()
}

pub(in super::super) fn terminals_of(
    events: &[TopologyEvent],
    sequence: SequenceId,
) -> Vec<&'static str> {
    events
        .iter()
        .filter(|event| {
            event.body.sequence() == Some(sequence)
                && matches!(
                    event.body,
                    TopologyEventBody::MergeVerificationUnavailable { .. }
                        | TopologyEventBody::MergeVerificationInterrupted { .. }
                        | TopologyEventBody::MergePrepared { .. }
                        | TopologyEventBody::MergeRejected { .. }
                )
        })
        .map(|event| event.body.kind())
        .collect()
}

pub(in super::super) fn two_passes_recorded(wide: &Wide, sequence: SequenceId) {
    let events = wide.env.durable_events();
    let kinds = kinds_of(&events);
    let records = charged_records(&events);
    assert_eq!(
        records
            .iter()
            .map(|(recorded, _)| *recorded)
            .collect::<Vec<_>>(),
        vec![sequence],
        "one merge_verification_charged, for sequence {}: {kinds:?}",
        sequence.0
    );
    let passes: Vec<(String, Option<f64>)> = records
        .iter()
        .flat_map(|(_, reviews)| reviews.iter())
        .map(|review| (review.model.clone(), review.cost_usd))
        .collect();
    assert_eq!(
        passes,
        vec![
            ("scaffold-model".to_owned(), Some(PASS_COST)),
            ("scaffold-second-model".to_owned(), Some(PASS_COST))
        ],
        "the record holds both passes, in the order they were charged"
    );
    let key = started_key(&events, sequence);
    let replayed = crate::engine::topology::select::Spend::replay(&events);
    let without = crate::engine::topology::select::Spend::replay(&unrecorded(&events));
    let live = wide.run.spend();
    for (what, replayed, without, live) in [
        ("run", replayed.run_usd(), without.run_usd(), live.run_usd()),
        (
            "task",
            replayed.task_usd(key),
            without.task_usd(key),
            live.task_usd(key),
        ),
    ] {
        assert!(
            (replayed - live).abs() < 1e-9,
            "the {what}'s replayed total {replayed} is its live total {live}"
        );
        assert!(
            (replayed - without - 2.0 * PASS_COST).abs() < 1e-9,
            "the record carries the {what}'s two passes, $0.50: {without} -> {replayed}"
        );
    }
}

pub(in super::super) fn no_second_offer(wide: &Wide) {
    assert!(
        !wide
            .run
            .warnings()
            .iter()
            .any(|warning| warning.contains(DUPLICATE_OFFER)),
        "no second record was offered: {:?}",
        wide.run.warnings()
    );
}

pub(in super::super) fn records_both_passes(wide: &Wide, sequence: SequenceId) {
    two_passes_recorded(wide, sequence);
    no_second_offer(wide);
}

pub(in super::super) fn stale_at_width_one(
    tag: &str,
    verify_reviewers: usize,
    ceiling: crate::engine::topology::select::Ceiling,
) -> Wide {
    let tasks = two();
    let mut wide = Wide::durable(
        tag,
        &tasks,
        3,
        reviewing(verify_reviewers),
        holding(&tasks, &[]),
    );
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let mut shut = false;
    let mut scheduler = Scheduler::scripted(
        &runner,
        Box::new(move |view: &Quiescent<'_>| {
            if shut {
                return None;
            }
            if view
                .live
                .iter()
                .any(|(_, identity)| matches!(identity, Identity::Verification { .. }))
            {
                shut = true;
                assert!(view.injector.inject(ToCoordinator::Shutdown));
                return Some(Release::Injected);
            }
            released(view, |invocation| attempt_key(invocation) == Some(0))
        }),
    );
    let error = drive(&mut wide, Some(&mut scheduler)).expect_err("the shutdown ends the command");
    drop(scheduler);
    assert!(error.to_string().contains("shut down"), "{error}");
    let events = wide.env.durable_events();
    assert_eq!(count(&events, "task_merged"), 1, "{:?}", kinds_of(&events));
    assert_eq!(
        kinds_of(&events).last(),
        Some(&"merge_verification_started"),
        "the first verification was shut down at its gate, before any pass: {:?}",
        kinds_of(&events)
    );
    let (_, resumed) = wide
        .resume("inc-2", answering_two(), ceiling)
        .expect("the next process resumes the shut-down run");
    assert_eq!(
        terminals_of(&resumed.env.durable_events(), SequenceId(1)),
        vec!["merge_verification_interrupted"],
        "the resume settles the shut-down verification interrupted: {:?}",
        kinds_of_log(&resumed)
    );
    resumed
}

pub(in super::super) fn snapshot_add() -> crate::topology::effects::EffectSiteId {
    crate::topology::effects::EffectSiteId::Snapshot(crate::topology::effects::SnapshotSite::Add)
}

pub(in super::super) fn verifying(fold: &TopologyFold, sequence: SequenceId) -> bool {
    fold.transaction().is_some_and(|open| {
        open.sequence == sequence
            && matches!(
                open.class,
                crate::topology::fold::TransactionClass::VerificationStarted { .. }
            )
    })
}

pub(in super::super) fn review_pass(invocation: &InvocationId, pass: u32) -> bool {
    matches!(
        invocation,
        InvocationId::Sequence {
            role: crate::runner::invocation::SequenceRole::ReviewPass(index),
            ..
        } if *index == pass
    )
}

pub(in super::super) fn sequence_invocation(invocation: &InvocationId) -> bool {
    matches!(invocation, InvocationId::Sequence { .. })
}

pub(in super::super) fn verification_live(view: &Quiescent<'_>) -> bool {
    view.live
        .iter()
        .any(|(_, identity)| matches!(identity, Identity::Verification { .. }))
}

pub(in super::super) struct ArmingOnTheFault {
    pub(in super::super) inner: crate::engine::topology::seams::HarnessTopologyHooks,
    pub(in super::super) effects: FailingOnce,
    pub(in super::super) harness:
        std::sync::Arc<std::sync::Mutex<crate::topology::effects::HookHarness>>,
    pub(in super::super) arm: Option<(
        crate::topology::effects::SubEffectPoint,
        crate::topology::effects::InjectionMode,
    )>,
    pub(in super::super) abort_at_the_next_append: bool,
}

impl ArmingOnTheFault {
    pub(in super::super) fn over(
        wide: &Wide,
        passing: u32,
        arm: Option<(
            crate::topology::effects::SubEffectPoint,
            crate::topology::effects::InjectionMode,
        )>,
    ) -> Self {
        Self {
            inner: wide.env.hooks(),
            effects: FailingOnce {
                effects: crate::workspace_manager::HarnessEffects::new(std::sync::Arc::clone(
                    &wide.env.harness,
                )),
                fail_at: Some((snapshot_add(), passing)),
            },
            harness: std::sync::Arc::clone(&wide.env.harness),
            arm,
            abort_at_the_next_append: false,
        }
    }

    pub(in super::super) fn fired(&self) -> bool {
        self.effects.fail_at.is_none()
    }
}

impl crate::workspace_manager::EffectHooks for ArmingOnTheFault {
    fn phase(
        &mut self,
        site: crate::topology::effects::EffectSiteId,
        phase: crate::topology::effects::HookPhase,
    ) -> crate::topology::effects::Injection {
        let answer = self.effects.phase(site, phase);
        if matches!(answer, crate::topology::effects::Injection::Error) {
            if let Some((point, mode)) = self.arm.take() {
                self.harness
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .arm(
                        crate::topology::effects::EffectSiteId::Event(
                            crate::topology::effects::EventSite::Append,
                        ),
                        point,
                        mode,
                    )
                    .expect("the Event append supports the mode at the point");
            }
        }
        answer
    }

    fn durability_ledger(&self) -> crate::util::DurabilityLedger {
        self.effects.durability_ledger()
    }

    fn refusal_cause(&self) -> Option<String> {
        self.effects.refusal_cause()
    }
}

impl crate::events::log::EventHooks for ArmingOnTheFault {
    fn phase(
        &mut self,
        site: crate::topology::effects::EventSite,
        phase: crate::topology::effects::HookPhase,
    ) {
        if self.abort_at_the_next_append
            && self.fired()
            && site == crate::topology::effects::EventSite::Append
            && phase == crate::topology::effects::HookPhase::Before
        {
            std::process::abort();
        }
        self.inner.events().phase(site, phase);
    }

    fn point(
        &mut self,
        site: crate::topology::effects::EventSite,
        point: crate::topology::effects::SubEffectPoint,
        mode: crate::topology::effects::InjectionMode,
    ) -> crate::topology::effects::Injection {
        self.inner.events().point(site, point, mode)
    }

    fn written_kill_shape(
        &mut self,
        site: crate::topology::effects::EventSite,
    ) -> crate::events::log::WrittenShape {
        self.inner.events().written_kill_shape(site)
    }

    fn durability_ledger(&self) -> crate::util::DurabilityLedger {
        crate::events::log::EventHooks::durability_ledger(self.inner.event_observer())
    }

    fn synced(&mut self, record: &crate::events::log::SyncRecord) {
        self.inner.events().synced(record);
    }
}

impl TopologyHooks for ArmingOnTheFault {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        self
    }

    fn rundir(&mut self) -> &mut dyn crate::rundir::RunDirHooks {
        self.inner.rundir()
    }

    fn events(&mut self) -> &mut dyn crate::events::log::EventHooks {
        self
    }

    fn container(&mut self) -> &mut dyn crate::runner::container::ContainerHooks {
        self.inner.container()
    }

    fn spawn(&mut self) -> &mut dyn crate::agent::proc::SpawnHooks {
        self.inner.spawn()
    }

    fn folded(&mut self, fold: &TopologyFold, events: &[TopologyEvent]) {
        self.inner.folded(fold, events);
    }
}

pub(in super::super) fn run_cancelled_verification_kill_child() {
    let dir = std::path::PathBuf::from(
        crate::util::test_ambient::env_var_os("UPSTROKE_TEST_KILL_DIR")
            .expect("the parent names the handoff"),
    );
    let tasks = three();
    let armed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut wide = Wide::durable(
        "coordinator-cancelled-kill",
        &tasks,
        3,
        WidePlans::default(),
        holding(&tasks, &[]),
    );
    wide.env.answers = std::sync::Arc::new(DecliningOnceArmed(std::sync::Arc::clone(&armed)));
    hand_the_kill_root_off(&dir, &wide.env.fixture.root);
    let runner = std::sync::Arc::clone(&wide.env.runner);
    let harness = std::sync::Arc::clone(&wide.env.harness);
    let mut scheduler = cancelling(&runner, sibling_parked_on, move |view| {
        if !armed.swap(true, std::sync::atomic::Ordering::SeqCst) {
            harness
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .arm(
                    crate::topology::effects::EffectSiteId::Event(
                        crate::topology::effects::EventSite::Append,
                    ),
                    crate::topology::effects::SubEffectPoint::Synced,
                    crate::topology::effects::InjectionMode::Kill,
                )
                .expect("the Event append supports a kill after its sync");
        }
        released(view, |invocation| attempt_key(invocation) == Some(2))
    });
    let _ = drive(&mut wide, Some(&mut scheduler));
    panic!("the kill at the decline's synced append must have taken this process");
}

pub(in super::super) fn run_charged_record_kill_child() {
    let dir = std::path::PathBuf::from(
        crate::util::test_ambient::env_var("UPSTROKE_TEST_KILL_DIR")
            .expect("the parent names the handoff"),
    );
    let torn = match crate::util::test_ambient::env_var("UPSTROKE_TEST_KILL_SHAPE").as_deref() {
        Ok("before") => false,
        Ok("torn") => true,
        other => panic!("the parent names the kill shape: {other:?}"),
    };
    let mut wide = stale_at_width_one(RECORD_KILL_TAG, 3, unlimited());
    crate::workspace_manager::fixture::write_file(
        &dir.join(RECORD_HANDOFF),
        wide.env.fixture.root.to_string_lossy().as_bytes(),
    );
    let mut hooks = if torn {
        let mut hooks = ArmingOnTheFault::over(
            &wide,
            3,
            Some((
                crate::topology::effects::SubEffectPoint::Written,
                crate::topology::effects::InjectionMode::Kill,
            )),
        );
        hooks.inner = wide
            .env
            .hooks()
            .with_written_kill_shape(crate::events::log::WrittenShape::Torn);
        hooks
    } else {
        let mut hooks = ArmingOnTheFault::over(&wide, 3, None);
        hooks.abort_at_the_next_append = true;
        hooks
    };
    let seams = wide.env.seams();
    let _ = wide.run.step(&seams, &mut hooks);
    panic!("the kill at the record's append must have taken this process");
}
