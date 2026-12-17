#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

struct Siblings {
    root: InvocationId,
    sibling: InvocationId,
    holder: InvocationId,
}

struct ClosedSiblings<T> {
    wide: Wide,
    ids: Siblings,
    granted: Vec<InvocationId>,
    root: Answer,
    sibling: Answer,
    found: T,
}

fn with_two_closed_siblings<T>(
    tag: &str,
    body: impl FnOnce(&mut Coordinator<'_>, &Siblings) -> T,
) -> ClosedSiblings<T> {
    let tasks = [
        WideTask::independent("root"),
        WideTask::independent("holder"),
    ];
    let mut wide = Wide::started_with(tag, &tasks, 4, WidePlans::default(), holding(&tasks, &[]));
    wide.run
        .limit_slots(SlotLimits::new(1, 1).expect("positive limits"))
        .expect("an empty broker");
    let armed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    wide.env.answers = std::sync::Arc::new(DecliningOnceArmed(std::sync::Arc::clone(&armed)));
    let mut hooks = wide.env.hooks();
    let seams = wide.env.seams();
    for key in [TaskKey(0), TaskKey(1)] {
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
        .expect("the root and the unrelated holder start");
    }
    let source = CandidateRef {
        key: TaskKey(0),
        generation: GenerationId(0),
        commit_sha: crate::topology::events::CommitSha(wide.env.head(&wide.run)),
        candidate_ref: crate::topology::events::GitRef(
            "refs/upstroke/planted/sibling-source".to_owned(),
        ),
    };
    let mut running = sibling_parked_on(&wide.run, TaskKey(0), source.clone());
    running.pop();
    for event in running {
        wide.run
            .emit(event, &seams, &mut hooks)
            .expect("a fold-valid running sibling");
    }
    let ids = Siblings {
        root: AttemptIdentities::new(TaskKey(0), GenerationId(0), AttemptNumber(1)).worker(),
        sibling: AttemptIdentities::new(TaskKey(2), GenerationId(0), AttemptNumber(1)).worker(),
        holder: AttemptIdentities::new(TaskKey(1), GenerationId(0), AttemptNumber(1)).worker(),
    };
    for (invocation, agent, pool, admission) in [
        (&ids.holder, "a", None, Admission::Granted),
        (&ids.root, "a", Some("p"), Admission::Pending),
        (&ids.sibling, "b", Some("p"), Admission::Pending),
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
    let mut asking = sibling_parked_on(&wide.run, TaskKey(0), source);
    if let Some(TopologyEventBody::TaskSpawned { data }) = asking.first_mut() {
        data.spawn.entry.display_id = crate::ir::TaskId::from(
            crate::topology::registry::repair_display_id(2, &crate::ir::TaskId::from("root"))
                .as_str(),
        );
        if let Some(lineage) = data.spawn.entry.lineage.as_mut() {
            lineage.index = 2;
        }
    }
    for event in asking {
        wide.run
            .emit(event, &seams, &mut hooks)
            .expect("a fold-valid embedded question");
    }
    armed.store(true, std::sync::atomic::Ordering::SeqCst);
    wide.run
        .ingest_answers(&seams, &mut hooks)
        .expect("the decline is ingested")
        .expect("an answer");
    assert!(
        !wide.run.fold().run_is_ending(),
        "the decline does not halt"
    );

    let pipelines = wide.env.pipelines();
    let (outbox, inbox) = mpsc::unbounded_channel();
    let (injector, injected) = mpsc::unbounded_channel();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .build()
        .expect("a runtime");
    let (root_reply, root) = oneshot::channel();
    let (sibling_reply, sibling) = oneshot::channel();
    let live = BTreeMap::from([
        (
            PipelineId(1),
            Live {
                identity: attempt_identity(0),
                cancel: Cancellation::new(),
                cancelled: false,
                busy: Busy::Awaiting,
                running: None,
                job: None,
            },
        ),
        (
            PipelineId(2),
            Live {
                identity: attempt_identity(2),
                cancel: Cancellation::new(),
                cancelled: false,
                busy: Busy::Awaiting,
                running: None,
                job: None,
            },
        ),
        (
            PipelineId(3),
            Live {
                identity: attempt_identity(1),
                cancel: Cancellation::new(),
                cancelled: false,
                busy: Busy::Invoking(ids.holder.clone()),
                running: Some(ids.holder.clone()),
                job: None,
            },
        ),
    ]);
    let replies = BTreeMap::from([
        (ids.root.clone(), (PipelineId(1), root_reply)),
        (ids.sibling.clone(), (PipelineId(2), sibling_reply)),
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
            next: 3,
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
                live.identity.open_in(coordinator.run) == (*pipeline == PipelineId(3))
            }),
            "the decline closed the root's and the sibling's attempts, not the holder's"
        );
        body(&mut coordinator, &ids)
    };
    ClosedSiblings {
        wide,
        ids,
        granted: log.0,
        root,
        sibling,
        found,
    }
}

pub(super) fn run_stopping_two_closed_pipelines_grants_neither_the_pair_the_first_one_frees() {
    let mut closed = with_two_closed_siblings("coordinator-reconcile-grants", |coordinator, _| {
        coordinator.reconcile();
        (
            coordinator
                .live
                .get(&PipelineId(2))
                .map(|live| live.cancelled),
            coordinator.run.warnings().to_vec(),
        )
    });
    let (sibling_cancelled, warnings) = closed.found;
    assert_eq!(
        answered(&mut closed.root),
        Some(false),
        "the root's pending request was refused"
    );
    assert_eq!(
        answered(&mut closed.sibling),
        Some(false),
        "the sibling's request, granted the pair the root's withdrawal freed, was refused, \
         not answered with the grant: granted {:?}",
        closed.granted
    );
    assert!(
        closed.granted.is_empty(),
        "no invocation of a closed identity was handed out as granted: {:?}",
        closed.granted
    );
    assert_eq!(sibling_cancelled, Some(true), "the sibling was stopped too");
    assert!(
        warnings.iter().any(|warning| warning.contains(&format!(
            "the broker granted `{}` to pipeline 2",
            closed.ids.sibling
        ))),
        "{warnings:?}"
    );
    let ledger = closed.wide.run.broker_mut().invocations();
    assert!(
        ledger.settled(&closed.ids.root) && ledger.settled(&closed.ids.sibling),
        "both closed requests are settled cancelled: running {:?}, pending {:?}",
        ledger.running(),
        ledger.pending()
    );
    assert!(
        !ledger.slots().holds(&closed.ids.sibling) && ledger.slots().holds(&closed.ids.holder),
        "the sibling holds no pair and the unrelated holder keeps its own"
    );
    assert_eq!(ledger.running(), vec![closed.ids.holder.render().as_str()]);
    assert!(ledger.pending().is_empty());
}

pub(super) fn run_a_pipeline_whose_identity_closed_is_granted_nothing_before_it_is_stopped() {
    let sibling_gate =
        AttemptIdentities::new(TaskKey(2), GenerationId(0), AttemptNumber(1)).gate(0, 0);
    let mut closed =
        with_two_closed_siblings("coordinator-closed-granted-nothing", |coordinator, ids| {
            let (admit_reply, mut admitted) = oneshot::channel();
            coordinator
                .handle(
                    Origin::Pipeline,
                    ToCoordinator::Admit {
                        pipeline: PipelineId(2),
                        invocation: sibling_gate.clone(),
                        pair: None,
                        reply: admit_reply,
                    },
                )
                .expect("an admission is handled");
            let (snapshot_reply, mut snapshot) = oneshot::channel();
            coordinator
                .handle(
                    Origin::Pipeline,
                    ToCoordinator::SnapshotBegin {
                        pipeline: PipelineId(2),
                        reply: snapshot_reply,
                    },
                )
                .expect("a snapshot request is handled");
            let (waiting_reply, mut waited) = oneshot::channel();
            coordinator.gate.mode = GateMode::Closed;
            coordinator
                .gate
                .waiting
                .push_back((PipelineId(2), waiting_reply));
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
        });
    let (admitted, snapshot, waited, snapshots_held) = closed.found;
    let freed = (answered(&mut closed.root), answered(&mut closed.sibling));
    assert_eq!(
        (
            admitted,
            snapshot,
            waited,
            snapshots_held,
            freed,
            closed.granted.clone()
        ),
        (
            Some(false),
            Some(false),
            Some(false),
            0,
            (Some(false), Some(false)),
            Vec::new()
        ),
        "every grant a closed pipeline asked for or was queued for was refused: its gate's \
         registration, its snapshot request, its queued snapshot when the gate opened, and \
         the pair the holder's end freed (to the closed root, then to the closed sibling); \
         (admitted, snapshot, queued snapshot, snapshots held, (root, sibling), handed out)"
    );
    let ledger = closed.wide.run.broker_mut().invocations();
    assert!(
        ledger.running().is_empty() && ledger.pending().is_empty(),
        "running {:?}, pending {:?}",
        ledger.running(),
        ledger.pending()
    );
    assert!(
        !ledger.settled(&sibling_gate) && ledger.registered() == 3,
        "the closed sibling's gate was never registered"
    );
}

fn broker_grants(coordinator: &mut Coordinator<'_>) -> u32 {
    coordinator.run.broker_mut().invocations().slots().granted()
}

pub(super) fn run_a_recorded_halt_withdraws_every_waiting_request_before_reconciliation_frees_a_pair()
 {
    let mut behind = with_a_waiter_behind_a_decline(
        "coordinator-halt-before-reconcile",
        Decline::Halting,
        |coordinator, _| {
            let before = broker_grants(coordinator);
            coordinator.admit().expect("the pass acts on the halt");
            let after = broker_grants(coordinator);
            let vouched: Vec<(String, bool)> = closure::in_flight(coordinator.run.fold())
                .iter()
                .map(|item| (item.describe(), coordinator.cancelled_work.vouches(item)))
                .collect();
            (
                matches!(coordinator.interrupt, Some(Interrupt::Halt)),
                coordinator
                    .live
                    .iter()
                    .filter(|(_, live)| !live.cancelled)
                    .map(|(pipeline, _)| pipeline.0)
                    .collect::<Vec<_>>(),
                (before, after),
                vouched,
                coordinator.run.warnings().to_vec(),
            )
        },
    );
    let (halted, uncancelled, grants, vouched, warnings) = behind.found;
    assert_eq!(
        (
            halted,
            uncancelled,
            grants,
            answered(&mut behind.root),
            answered(&mut behind.waiter),
            behind.granted.clone()
        ),
        (
            true,
            Vec::new(),
            (1, 1),
            Some(false),
            Some(false),
            Vec::new()
        ),
        "the halt the fold records is acted on before reconciliation: every live pipeline is \
         cancelled and both waiting requests are withdrawn while pending and refused, so the \
         broker grants nothing and nothing is handed out; (halted, uncancelled pipelines, \
         broker grants before and after the pass, root, waiter, handed out)"
    );
    assert!(
        vouched.len() == 3 && vouched.iter().all(|(_, vouched)| *vouched),
        "the holder's, the waiter's and the asker's attempts are in flight and vouched for \
         the closure: {vouched:?}"
    );
    assert!(
        !warnings
            .iter()
            .any(|warning| warning.contains("the broker granted")),
        "no grant was computed to be withdrawn: {warnings:?}"
    );
    let ledger = behind.wide.run.broker_mut().invocations();
    assert!(
        ledger.settled(&behind.ids.root) && ledger.settled(&behind.ids.waiter),
        "both waiting requests are settled cancelled: running {:?}, pending {:?}",
        ledger.running(),
        ledger.pending()
    );
    assert_eq!(
        (ledger.running(), ledger.pending().is_empty()),
        (vec![behind.ids.holder.render().as_str()], true),
        "only the holder's invocation runs, to be released by its own end"
    );
    assert!(!ledger.slots().holds(&behind.ids.waiter));
}

pub(super) fn run_a_budget_stop_drains_so_the_pair_reconciliation_frees_reaches_an_open_waiter() {
    let mut behind = with_a_waiter_behind_a_decline(
        "coordinator-budget-before-reconcile",
        Decline::UnderABudgetStop,
        |coordinator, _| {
            coordinator.admit().expect("the pass drains");
            (
                coordinator.interrupt.is_some(),
                coordinator
                    .live
                    .iter()
                    .filter(|(_, live)| live.cancelled)
                    .map(|(pipeline, _)| pipeline.0)
                    .collect::<Vec<_>>(),
            )
        },
    );
    let (interrupted, cancelled) = behind.found;
    assert_eq!(
        (
            interrupted,
            cancelled,
            answered(&mut behind.root),
            answered(&mut behind.waiter),
            behind.granted.clone()
        ),
        (
            false,
            vec![1],
            Some(false),
            Some(true),
            vec![behind.ids.waiter.clone()]
        ),
        "a budget stop is not a halt: the pass stops only the root, whose identity the \
         decline closed, and the pair its withdrawal frees is granted to the open waiter, \
         which drains to its settlement; (interrupted, cancelled pipelines, root, waiter, \
         handed out)"
    );
    let ledger = behind.wide.run.broker_mut().invocations();
    assert_eq!(
        (
            ledger.settled(&behind.ids.root),
            ledger.running(),
            ledger.pending().is_empty()
        ),
        (
            true,
            vec![
                behind.ids.holder.render().as_str(),
                behind.ids.waiter.render().as_str()
            ],
            true
        )
    );
}

pub(super) fn run_no_grant_reaches_an_open_pipeline_between_a_recorded_halt_and_the_pass_that_acts_on_it()
 {
    let mut behind = with_a_waiter_behind_a_decline(
        "coordinator-halted-grant-sites",
        Decline::Halting,
        grant_sites,
    );
    let (admitted, snapshot, waited, snapshots_held) = behind.found;
    let freed = (answered(&mut behind.root), answered(&mut behind.waiter));
    assert_eq!(
        (
            admitted,
            snapshot,
            waited,
            snapshots_held,
            freed,
            behind.granted.clone()
        ),
        (
            Some(false),
            Some(false),
            Some(false),
            0,
            (Some(false), Some(false)),
            Vec::new()
        ),
        "with the halt recorded and not yet acted on, every grant an open pipeline asked for \
         or was queued for was refused: the asker's slotted registration, its snapshot \
         request, its queued snapshot when the gate opened, and the pair the holder's end \
         freed (to the closed root, then, withdrawn, to the open waiter); (admitted, \
         snapshot, queued snapshot, snapshots held, (root, waiter), handed out)"
    );
    let ledger = behind.wide.run.broker_mut().invocations();
    assert!(
        ledger.running().is_empty() && ledger.pending().is_empty(),
        "running {:?}, pending {:?}",
        ledger.running(),
        ledger.pending()
    );
    assert!(
        !ledger.settled(&behind.ids.asker) && ledger.registered() == 3,
        "the asker's worker was never registered"
    );
}
