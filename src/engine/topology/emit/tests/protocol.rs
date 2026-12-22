use super::*;

// ---------------------------------------------------------------------------
// The emit path's own order
// ---------------------------------------------------------------------------

/// `emit`: "a `FoldError` aborts **before any write**", and `apply_delta` runs
/// "only after the funnel returned `Ok`".
///
/// The two aborts and the one success, each read off the log's bytes rather
/// than off the returned value.
#[test]
fn a_refused_transition_is_never_appended_and_a_successful_one_is_applied_after_it() {
    let mut fixture = Fixture::started("emit-order");
    let sealed = fixture.log_bytes();

    // A second `run_started` is refused by the fold. Nothing is written.
    let error = fixture
        .emit(run_started_body())
        .expect_err("a run begins once");
    assert!(matches!(
        error,
        EmitError::Refused(FoldError::AlreadyStarted)
    ));
    assert!(error.wrote_nothing());
    assert_eq!(
        fixture.log_bytes(),
        sealed,
        "a refused transition was appended"
    );
    assert!(
        !fixture.fold.is_poisoned(),
        "a pre-append refusal poisons nothing"
    );

    // A `budget_exceeded` for an epoch this run is not in is refused by the
    // fold too — a different refusal, so "nothing is written" is not resting on
    // one code path.
    let error = fixture
        .emit(TopologyEventBody::BudgetExceeded {
            data: BudgetExceeded4 {
                epoch: Epoch(7),
                ..match budget_body() {
                    TopologyEventBody::BudgetExceeded { data } => data,
                    _ => panic!("budget_body is a budget_exceeded"),
                }
            },
        })
        .expect_err("a stop belongs to the epoch that hit the ceiling");
    assert!(matches!(error, EmitError::Refused(_)));
    assert_eq!(fixture.log_bytes(), sealed);

    // And the success: applied, and applied *after* the bytes were durable.
    let applied = fixture.emit(budget_body()).expect("this one applies");
    assert_eq!(applied.body.kind(), "budget_exceeded");
    assert!(fixture.fold.budget_stop().is_some());
    let after = fixture.log_bytes();
    assert!(after.len() > sealed.len());
    assert!(after.ends_with(b"\n"));
}

pub(super) fn run_a_refusal_before_the_append_was_entered_does_not_run_the_protocol() {
    let mut fixture = Fixture::started("not-entered");
    let sealed = fixture.log_bytes();

    // Poison the handle without poisoning the fold, which is exactly the state
    // the funnel is in after an entered failure and the fold is not.
    fixture.arm(
        EventSite::Append,
        SubEffectPoint::Synced,
        InjectionMode::ErrorReturn,
    );
    let error = fixture.emit(budget_body()).expect_err("the sync fails");
    assert!(error.append_error().is_some());
    assert!(fixture.log.poisoned_at().is_some());
    fixture.disarm();

    // Now un-poison the fold, leaving the handle poisoned. A real coordinator
    // never reaches this state; the point is that if it did, the protocol would
    // not run a second time on an append that was refused at the door.
    fixture.fold = resume(&fixture.paths).into_log_and_fold().3;
    let after_reopen = fixture.log_bytes();
    let error = fixture
        .emit(pool_body())
        .expect_err("a poisoned handle appends nothing");
    match &error {
        EmitError::NotEntered(cause) => {
            assert!(cause.to_string().contains("handle is poisoned"), "{cause}")
        }
        other => panic!("a pre-entry refusal ran the protocol: {other}"),
    }
    assert!(error.wrote_nothing());
    assert_eq!(
        fixture.log_bytes(),
        after_reopen,
        "a refusal at the door still wrote"
    );
    assert!(
        after_reopen.starts_with(&sealed) && after_reopen.len() > sealed.len(),
        "the first failure's line is durable, so the second emit really is a later one"
    );
    assert!(
        !fixture.fold.is_poisoned(),
        "the protocol ran for an append that was never entered"
    );
    // And nothing else the protocol does happened either.
    assert!(fixture.reservations.is_empty() && fixture.invocations.balances());
    assert!(
        fixture.non_event_sites().is_empty(),
        "{:?}",
        fixture.non_event_sites()
    );
}

/// The gate timeout a replay of the fixture yields.
/// Written out rather than computed from the codec, which would make the codec
/// its own oracle.
const LOSSY_AS_READ_BACK: Duration = Duration::from_millis(60_000);

/// The gate timeout a run record — live or replayed — actually holds.
#[track_caller]
fn gate_timeout(started: &RunStarted4) -> Duration {
    started
        .gate_cmds
        .first()
        .expect("the fixture records one gate")
        .timeout
}

/// INV-02, first clause: "live state and replay use **one checked transition
/// over the exact wire event**".
///
/// Three things have to be one value for that to be true — what `emit` returns,
/// what the *live fold* holds, and what a replay of the log builds — and the
/// fixture's gate timeout is sub-millisecond precisely so that they *can*
/// differ. Each of the three is read from its own source: the return value,
/// `fold.started()`, and the committed bytes parsed back off disk.
///
/// This is `PR5-CORRECTNESS-015`'s shape. `Ok(written) -> Ok(event)`, and
/// `plan_transition(&checked) -> plan_transition(&event)`, are both invisible
/// to a fixture whose every field round-trips unchanged.
#[test]
fn emit_returns_the_event_a_replay_of_this_log_yields() {
    let mut fixture = Fixture::new("round-trip");
    assert_eq!(
        gate_timeout(&run_started()),
        LOSSY_CONSTRUCTED,
        "the fixture must carry a value the wire cannot hold, or this proves nothing"
    );
    assert_ne!(LOSSY_CONSTRUCTED, LOSSY_AS_READ_BACK);

    let returned = fixture
        .emit(run_started_body())
        .expect("run_started applies");

    // (1) What `emit` returned.
    match &returned.body {
        TopologyEventBody::RunStarted { data } => assert_eq!(
            gate_timeout(data),
            LOSSY_AS_READ_BACK,
            "emit returned the event it built rather than the one the wire gives back"
        ),
        other => panic!("not a run_started: {}", other.kind()),
    }
    assert_eq!(
        returned.ts, "2026-08-23T09:41:02Z",
        "the clock seam decides the timestamp"
    );

    // (2) What the live fold holds. `apply_delta` applies the delta
    // `plan_transition` produced, and that delta carries whichever event
    // `plan_transition` was handed — so this is the assertion that it was the
    // checked one.
    assert_eq!(
        gate_timeout(fixture.fold.started().expect("the run started")),
        LOSSY_AS_READ_BACK,
        "the live fold holds more than a replay could ever restore"
    );

    // (3) What a replay builds, from the bytes rather than from either.
    let bytes = fixture.log_bytes();
    let replayed = TopologyFold::parse_log(&bytes).expect("the log parses");
    assert_eq!(replayed.len(), 1);
    assert_eq!(replayed[0], returned, "the log and memory hold two values");
    assert_eq!(
        gate_timeout(
            resume(&fixture.paths)
                .fold()
                .started()
                .expect("the run started")
        ),
        LOSSY_AS_READ_BACK
    );
}

/// Every schema-4 append site reaches the protocol, and each reports under its
/// own site.
///
/// `PR4-CONF-002` is in the standing ledger for exactly this shape: a grid that
/// drove one site and reasoned about the others left both contract-named paths
/// emitting no evidence with the whole suite green.
#[test]
fn every_append_site_reaches_the_protocol_under_its_own_site() {
    /// One append site, the kind that belongs at it, and whether that kind
    /// needs a started run in front of it.
    struct Case {
        site: EventSite,
        kind: &'static str,
        body: fn() -> TopologyEventBody,
        needs_start: bool,
    }

    let cases = vec![
        Case {
            site: EventSite::AppendFirst,
            kind: "run_started",
            body: run_started_body,
            needs_start: false,
        },
        Case {
            site: EventSite::Append,
            kind: "budget_exceeded",
            body: budget_body,
            needs_start: true,
        },
        Case {
            site: EventSite::AppendInformational,
            kind: "pool_exhausted",
            body: pool_body,
            needs_start: true,
        },
    ];
    assert_eq!(
        cases.iter().map(|case| case.site).collect::<Vec<_>>(),
        crate::events::log::TOPOLOGY_APPEND_SITES,
        "every site the funnel accepts needs a case of its own kind"
    );

    for Case {
        site,
        kind,
        body,
        needs_start,
    } in cases
    {
        let tag = format!("site-{}", site.name());
        let mut fixture = if needs_start {
            Fixture::started(&tag)
        } else {
            Fixture::new(&tag)
        };
        fixture.arm(site, SubEffectPoint::Synced, InjectionMode::ErrorReturn);
        let error = match fixture.emit(body()) {
            Ok(_) => panic!("`{kind}` was appended despite the injected sync failure"),
            Err(error) => error,
        };
        let failed = append_error(&error);
        assert_eq!(failed.site, site, "`{kind}` was filed under the wrong site");
        assert_eq!(failed.kind, kind);
        assert_eq!(failed.outcome, AppendOutcome::Present);
        assert_eq!(failed.run_id, RUN_ID, "the refusal names the run");
        assert!(failed.to_string().contains(RUN_ID), "{failed}");
        assert!(failed.to_string().contains(kind), "{failed}");
        assert_eq!(
            failed.creator_disposition().is_some(),
            site == EventSite::AppendFirst
        );

        // The log the protocol left, replayed twice to the fold the next
        // process's barrier recovers from it.
        assert_replays_twice_to_the_next_open(&fixture.paths);
    }
}

/// `HarnessEventHooks` answers all four of `EventHooks`'s questions.
///
/// The regression this pins is the one PR7 found: the observer overrode `phase`
/// and `point` only, so the shared bundle recorded that `Event.OpenLog` ran and
/// nothing about what it made durable — for the funnel whose contract is almost
/// entirely durability. With the two overrides missing, `ledger()` is empty and
/// `syncs()` is empty while the funnel demonstrably synced.
#[test]
fn the_harness_event_observer_reports_durability_as_well_as_sites() {
    let harness = Arc::new(Mutex::new(HookHarness::new()));
    let observer = HarnessEventHooks::new(Arc::clone(&harness));
    assert!(
        !observer.ledger().is_recording(),
        "recording is opt-in, as it is for every other family"
    );

    let mut recording = HarnessEventHooks::new(Arc::clone(&harness)).recording_durability();
    let paths = Scratch::acquire("harness-durability");
    let mut warnings = Vec::new();
    let mut log = EventLog::open_hooked(
        EventSite::OpenLog,
        &paths.events(),
        &mut warnings,
        &mut recording,
    )
    .expect("open");
    let (line, _) = TopologyLine::round_trip(&TopologyEvent {
        ts: "2026-08-23T09:41:02Z".to_owned(),
        body: run_started_body(),
    })
    .expect("run_started survives its wire format");
    log.append_topology_hooked(EventSite::AppendFirst, &line, &mut recording)
        .expect("append");

    // The site half still reaches the shared harness.
    assert!(
        harness
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .observed(
                EffectSiteId::Event(EventSite::AppendFirst),
                HookPhase::Before
            ),
        "the sites stopped reaching the harness"
    );

    // The durability half now reaches the observer, in order.
    assert_eq!(
        recording.ledger().steps(),
        vec![
            // The open created the log and fsynced its directory, then synced
            // the (empty) prefix.
            DurableStep::SyncedDirectory,
            DurableStep::SyncedFile,
            // The append: one write of the whole line, then flush, then sync.
            DurableStep::Wrote,
            DurableStep::Flushed,
            DurableStep::SyncedData,
        ],
        "the funnel's own order, which no `(site, phase)` key can express"
    );

    // And the per-sync records, which are what `proof_tests[9]` reads.
    let syncs = recording.syncs();
    assert!(
        syncs.iter().any(|record| record.site == EventSite::OpenLog
            && record.point == SubEffectPoint::SyncPrefix
            && record.target == SyncTarget::LogFile),
        "the prefix sync was not reported: {syncs:?}"
    );

    // Clones share both logs, which is what lets a bundle hand a clone into a
    // funnel body and a test still read what the body recorded.
    let clone = recording.clone();
    assert_eq!(clone.syncs().len(), syncs.len());
    assert_eq!(
        clone.ledger().records().len(),
        recording.ledger().records().len()
    );
}

/// The third override, and the only way `WrittenShape::Torn` is reachable.
///
/// `SubEffectPoint::Written`'s frozen kill entry tables **two** durable shapes
/// under one key — torn, and complete-unsynced — so no arming can choose
/// between them and `EventHooks::written_kill_shape` is the choice. While
/// `HarnessEventHooks` left that default in place, T-APPEND's (w) row was
/// unreachable through the shared bundle however a suite armed it, and the
/// omission was invisible: with nothing armed the two shapes write the same
/// bytes.
///
/// Which is why this asserts on the **ledger** rather than on the file. The
/// torn shape is two `write_all`s with the kill consult between them; the
/// complete one is the single `write_all` production performs. Same bytes,
/// different primitives, and only the second observable is the one the shape
/// moves.
#[test]
fn the_harness_event_observer_can_ask_for_the_torn_written_shape() {
    fn append_through(shape: Option<WrittenShape>) -> (Vec<u8>, Vec<DurableRecord>) {
        let paths = Scratch::acquire("written-shape");
        let harness = Arc::new(Mutex::new(HookHarness::new()));
        let mut hooks = HarnessTopologyHooks::new(Arc::clone(&harness)).recording_durability();
        if let Some(shape) = shape {
            hooks = hooks.with_written_kill_shape(shape);
        }
        let mut warnings = Vec::new();
        let mut log = EventLog::open_hooked(
            EventSite::OpenLog,
            &paths.events(),
            &mut warnings,
            hooks.events(),
        )
        .expect("open");
        hooks.event_observer().ledger().clear();
        let (line, _) = TopologyLine::round_trip(&TopologyEvent {
            ts: "2026-08-23T09:41:02Z".to_owned(),
            body: run_started_body(),
        })
        .expect("run_started survives its wire format");
        log.append_topology_hooked(EventSite::AppendFirst, &line, hooks.events())
            .expect("append");
        let records = hooks
            .event_observer()
            .ledger()
            .records_for(&paths.events())
            .into_iter()
            .filter(|record| record.step == DurableStep::Wrote)
            .collect();
        (read(&paths.events()), records)
    }

    // The default is production's, and nothing about the bundle changes it.
    let (default_bytes, default_writes) = append_through(None);
    assert_eq!(
        default_writes.len(),
        1,
        "the default shape is one `write_all` of the whole line: {default_writes:?}"
    );

    // The complete shape asked for explicitly is the same shape.
    let (complete_bytes, complete_writes) = append_through(Some(WrittenShape::Complete));
    assert_eq!(complete_writes.len(), 1);

    // And the torn shape splits it, which is what puts a kill armed at
    // `Written` in the torn half of its entry.
    let (torn_bytes, torn_writes) = append_through(Some(WrittenShape::Torn));
    assert_eq!(
        torn_writes.len(),
        2,
        "the torn shape did not split the write: {torn_writes:?}"
    );
    assert!(
        torn_writes[0].len > 0 && torn_writes[1].len > 0,
        "both halves carry bytes: {torn_writes:?}"
    );
    assert_eq!(
        torn_writes[0].len + torn_writes[1].len,
        default_writes[0].len,
        "the two halves are the whole line"
    );

    // "moves where a kill lands and **not** what is durable": with nothing
    // armed all three produce the identical file.
    assert_eq!(default_bytes, complete_bytes);
    assert_eq!(default_bytes, torn_bytes);
    assert!(default_bytes.ends_with(b"\n"));
}

// ---------------------------------------------------------------------------
// The production emitter is this protocol, not a second copy of it
// ---------------------------------------------------------------------------

/// [`super::super::super::run::RunEmitter`] reaches the append-error protocol, and
/// **all five obligations are observed with the caller in the loop**.
///
/// **The assertion is that the forwarder forwards.** `EventEmitter` had one
/// implementation in this tree before the driver existed, and it was
/// `scaffold::FoldedEmitter` — which re-implements the append and therefore
/// runs none of the protocol's obligations. Every dispatch, attempt, settle and
/// candidate test drives through it, so "the pipeline's appends are protected
/// by the protocol" was a claim nothing checked.
///
/// So this drives the *production* emitter over an armed append and asks all
/// five. A `RunEmitter` that had grown its own append path — the duplication
/// shape this slice has paid for four times — would fail here.
///
/// # Why the caller is in the loop
///
/// Obligation (3) is no longer emit's. The ledger belongs to the driver,
/// because it is the same object every Runner process of an attempt registers
/// in and an emitter holding it could not lend it to the attempt that is
/// running. So the emitter hands back an [`super::super::EmitFailure`] and the caller
/// discharges — and `discharging` is the exact expression
/// `TopologyRun::emit` runs.
///
/// Asserting four here and hoping for the fifth is what this test refuses to
/// do: the obligation moved across this boundary, so this is the test that has
/// to watch it cross.
#[test]
fn the_production_emitter_reaches_the_append_error_protocol() {
    use super::super::super::dispatch::EventEmitter;
    use super::super::super::run::RunEmitter;

    let mut fixture = Fixture::started("run-emitter-forwards");

    // A reservation held and an invocation running, so "cancelled" is
    // distinguishable from "there was nothing to cancel" for (2) and (3).
    fixture
        .reservations
        .take(AAY, ReservationKind::Dispatch)
        .expect("the ledger is empty at process start");
    let gate = AttemptIdentities::new(AAY, GenerationId(0), AttemptNumber(1)).gate(0, 0);
    fixture
        .invocations
        .register(&gate)
        .expect("a fresh identity registers");

    fixture.arm(
        EventSite::Append,
        SubEffectPoint::WrittenFull,
        InjectionMode::ErrorReturn,
    );

    let failure = {
        let mut emitter = RunEmitter {
            identity: &fixture.identity,
            state: EmitState {
                fold: &mut fixture.fold,
                log: &mut fixture.log,
                events: &mut fixture.events,
                reservations: &mut fixture.reservations,
                warnings: &mut fixture.warnings,
            },

            clock: &fixture.clock,
            stopped: None,
            notifiers: &[],
        };
        emitter
            .emit(budget_body(), &mut fixture.hooks)
            .expect_err("the flush was made to fail")
    };

    // (3), and it is first because it is the one that moved. The report does
    // not exist until the ledger is handed over — `AppendError` carries a
    // private witness and `UncancelledAppend::cancelling` is its only
    // constructor — so reaching a count to assert is itself the proof.
    let super::super::EmitFailure::Undischarged(append) = failure else {
        panic!("an entered append did not report as one");
    };
    let report = append.cancelling(&mut fixture.invocations);
    assert_eq!(report.cancelled_invocations, 1);
    assert!(
        fixture.invocations.balances() && fixture.invocations.running().is_empty(),
        "an invocation was left running after the caller discharged"
    );

    // (1)
    assert!(
        fixture.fold.is_poisoned(),
        "the protocol's first obligation. An emitter that appended for itself \
         would leave the fold live here, and every effect after it would be \
         derived from state this process cannot vouch for"
    );

    // (2)
    assert!(report.report.cancelled_reservation);
    assert!(
        fixture.reservations.is_empty() && fixture.reservations.balances(),
        "the provisional reservation was left held"
    );

    // (4): no retry, no cleanup, no report from memory. Derived from the
    // harness so a site group added later is covered without editing a list.
    let ran = fixture.non_event_sites();
    assert!(ran.is_empty(), "the protocol performed an effect: {ran:?}");
    assert!(
        confirmed_absent(&fixture.paths.public.join("report.json")),
        "a report was written from the poisoned fold"
    );
    assert!(
        fixture.paths.public.is_dir() && fixture.paths.private.is_dir(),
        "the protocol removed a run directory"
    );

    // (5): the prefix was reopened and the barrier established, so the outcome
    // is an answer rather than an absence. Which answer depends on where the
    // injection cut, and the test does not care — it cares that one was
    // reached, because that is what the reopen produces.
    assert!(
        matches!(
            report.report.outcome,
            AppendOutcome::Present | AppendOutcome::Absent | AppendOutcome::Undetermined { .. }
        ),
        "the stable-prefix barrier did not run"
    );
    assert!(report.report.resumable());
}
