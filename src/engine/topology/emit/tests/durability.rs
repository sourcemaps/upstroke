use super::*;

/// `stable_prefix_barrier` (2): "`Event.OpenLog.SyncPrefix` successfully syncs
/// the complete surviving prefix … so that every newline-terminated line the
/// process can see is durable, **incl. a line an earlier process wrote but
/// never synced**"; and (6): "only then may promotion, CAS, cleanup, admission,
/// reporting, or any other fold-derived mutation proceed".
///
/// Two claims, and the second is an absence, so it is paired with a control
/// below: the same scan is re-run after one real `RunDir` effect and must then
/// find it.
#[test]
fn open_syncs_surviving_prefix_before_any_recovery_effect() {
    // An earlier process: `run_started` synced, then a second line written in
    // full and never synced — T-APPEND (e-u), the shape the barrier exists to
    // make durable.
    let mut earlier = Fixture::started("open-syncs-prefix");
    earlier.arm(
        EventSite::Append,
        SubEffectPoint::WrittenFull,
        InjectionMode::ErrorReturn,
    );
    let error = earlier
        .emit(budget_body())
        .expect_err("the flush was made to fail");
    let unsynced = read(&earlier.log_path());
    assert!(
        unsynced.ends_with(b"\n"),
        "the whole line reached the file: the newline is the commit marker"
    );
    assert_eq!(
        append_error(&error).outcome,
        AppendOutcome::Present,
        "the line is on disk; only its durability is in doubt"
    );
    let paths = earlier.paths.clone();
    drop(earlier);

    // A fresh process. One harness, five families, nothing armed.
    let harness = Arc::new(Mutex::new(HookHarness::new()));
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&harness)).recording_durability();
    let mut warnings = Vec::new();
    let prefix = establish_stable_prefix(
        &paths.events(),
        inputs(),
        None,
        &mut warnings,
        hooks.events(),
    )
    .expect("the barrier holds over the surviving prefix");

    // (2). The synced length is the filesystem's own answer and it covers the
    // line the earlier handle never synced.
    let on_disk = u64::try_from(unsynced.len()).expect("a test log fits in u64");
    let syncs = hooks.event_observer().syncs();
    let prefix_sync = syncs
        .iter()
        .find(|record| {
            record.site == EventSite::OpenLog
                && record.point == SubEffectPoint::SyncPrefix
                && record.target == SyncTarget::LogFile
        })
        .expect("the open synced the log file at its SyncPrefix point");
    assert_eq!(
        prefix_sync.len, on_disk,
        "the sync ledger's length is the file length after open"
    );
    assert_eq!(prefix_sync.path, paths.events());
    assert!(
        hooks
            .event_observer()
            .ledger()
            .records_for(&paths.events())
            .iter()
            .any(|record| record.step == DurableStep::SyncedFile && record.len == on_disk),
        "and the durability ledger agrees with it"
    );

    // The prefix really did carry both lines through the checked replay.
    assert!(prefix.fold().started().is_some());
    assert!(
        prefix.fold().budget_stop().is_some(),
        "the unsynced line is part of the proven prefix"
    );

    // (6). At the moment the barrier returned, nothing outside the Event group
    // had run at all.
    let during: Vec<EffectSiteId> = {
        let seen = harness
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        seen.coverage()
            .iter()
            .chain(seen.reached())
            .map(|seen| seen.site)
            .filter(|site| !matches!(site, EffectSiteId::Event(_)))
            .collect()
    };
    assert!(
        during.is_empty(),
        "a fold-derived effect ran before the barrier proved anything: {during:?}"
    );

    // The control. The same scan, after one real fold-derived effect, must find
    // it — otherwise the assertion above was measuring nothing.
    crate::rundir::write_report(&paths.public, &paths.private, &"a report", hooks.rundir())
        .expect("the control report is written");
    let after: Vec<EffectSiteId> = {
        let seen = harness
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        seen.coverage()
            .iter()
            .chain(seen.reached())
            .map(|seen| seen.site)
            .filter(|site| !matches!(site, EffectSiteId::Event(_)))
            .collect()
    };
    assert!(
        after.contains(&EffectSiteId::RunDir(RunDirSite::WriteReport)),
        "the scan cannot see a fold-derived effect at all: {after:?}"
    );
}

/// `stable_prefix_barrier`: "a failed sync (`SyncPrefix` returning `Err`) …
/// performs none of those effects: the write command ends … no append handle is
/// used, the run is NoRunFinished and resumable, and the next resume
/// re-establishes the barrier from (a0)".
#[test]
fn open_sync_failure_refuses_resumably_with_no_fold_derived_effect() {
    let mut fixture = Fixture::started("open-sync-failure");
    fixture.emit(budget_body()).expect("a second durable line");
    let before = fixture.log_bytes();
    let paths = fixture.paths.clone();
    drop(fixture);

    let harness = Arc::new(Mutex::new(HookHarness::new()));
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&harness)).recording_durability();
    harness
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .arm(
            EffectSiteId::Event(EventSite::OpenLog),
            SubEffectPoint::SyncPrefix,
            InjectionMode::ErrorReturn,
        )
        .expect("SyncPrefix declares an error-return mode");

    let mut warnings = Vec::new();
    let refusal = establish_stable_prefix(
        &paths.events(),
        inputs(),
        None,
        &mut warnings,
        hooks.events(),
    )
    .expect_err("a prefix that could not be synced authorizes nothing");

    // It names the step, and no handle came back — the `Result` is the whole of
    // "hands out nothing", because `StablePrefix` is the only thing that
    // carries one.
    assert_eq!(refusal.step, BarrierStep::SyncPrefix);
    assert!(
        refusal
            .to_string()
            .contains("No append handle was handed out"),
        "{refusal}"
    );

    // The sync never happened: the point is consulted *before* it, so an
    // injected failure stands in place of a successful sync rather than after
    // one.
    assert!(
        hooks.event_observer().syncs().is_empty(),
        "a refused SyncPrefix still reported a sync"
    );
    assert!(
        !hooks
            .event_observer()
            .ledger()
            .steps()
            .contains(&DurableStep::SyncedFile),
        "and still recorded one"
    );

    // Nothing was done. Nothing at all.
    assert_eq!(read(&paths.events()), before, "the refusal changed the log");
    let during: Vec<EffectSiteId> = {
        let seen = harness
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        seen.coverage()
            .iter()
            .chain(seen.reached())
            .map(|seen| seen.site)
            .filter(|site| !matches!(site, EffectSiteId::Event(_)))
            .collect()
    };
    assert!(
        during.is_empty(),
        "an effect survived the refusal: {during:?}"
    );
    assert!(
        confirmed_absent(&paths.public.join("report.json")),
        "a report was written from a barrier that did not hold"
    );

    // The arming really did fire — otherwise every assertion above is about a
    // barrier that simply succeeded and was never asked to fail.
    assert!(
        harness
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .observed(
                EffectSiteId::Event(EventSite::OpenLog),
                HookPhase::Point {
                    point: SubEffectPoint::SyncPrefix,
                    mode: InjectionMode::ErrorReturn,
                }
            ),
        "the injection never reached the funnel"
    );

    // Resumable: the next open repeats the barrier and it holds.
    harness
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .disarm();
    let prefix = establish_stable_prefix(
        &paths.events(),
        inputs(),
        None,
        &mut warnings,
        hooks.events(),
    )
    .expect("the next resume establishes the barrier");
    assert_eq!(prefix.bytes(), &before[..]);
    assert!(prefix.fold().budget_stop().is_some());
    // And the log replays twice to the fold a further open recovers.
    assert_replays_twice_to_the_next_open(&paths);
}

// ---------------------------------------------------------------------------
// The first append: the run's commitment boundary
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// The append-error protocol, one fault shape at a time
// ---------------------------------------------------------------------------

/// T-APPEND (e-w): "`write_all` failed after a partial write". The durable
/// state is the previous prefix, and `authoritative_state` is explicit that
/// **the live process does not know that** — "in the error-return cases the
/// live process does not know which prefix survived until it reopens, syncs,
/// rereads, and replays".
#[test]
fn append_error_after_partial_write_is_outcome_unknown_until_reopen_replay() {
    let mut fixture = Fixture::started("partial-write");
    let before = fixture.log_bytes();
    fixture.clear_durability();

    fixture.arm(
        EventSite::Append,
        SubEffectPoint::Written,
        InjectionMode::ErrorReturn,
    );
    let error = fixture
        .emit(budget_body())
        .expect_err("a partial write fails the append");
    let failed = append_error(&error);

    // What the *process* had, before the reopen: one `write_all` of fewer bytes
    // than the line, and nothing after it. That is the whole of what it knew,
    // and it is not enough to decide anything.
    let trace = fixture.durability();
    let wrote: Vec<&DurableRecord> = trace
        .iter()
        .filter(|record| record.step == DurableStep::Wrote)
        .collect();
    assert_eq!(
        wrote.len(),
        1,
        "one primitive attempt, not a retry: {trace:?}"
    );
    assert!(
        wrote[0].len > 0,
        "an (e-w) fault performs the partial write itself"
    );
    assert!(
        !trace
            .iter()
            .any(|record| matches!(record.step, DurableStep::Flushed | DurableStep::SyncedData)),
        "the failure was at Written; nothing after it ran: {trace:?}"
    );
    assert!(
        failed.cause.to_string().contains(INJECTED_PREFIX),
        "the funnel's own error is what says where the outcome became unknown: {}",
        failed.cause
    );
    assert!(
        failed
            .cause
            .to_string()
            .contains(SubEffectPoint::Written.name()),
        "and it names the point: {}",
        failed.cause
    );

    // And what the reopen, sync, reread and replay then established.
    assert_eq!(failed.outcome, AppendOutcome::Absent);
    assert_eq!(
        read(&fixture.log_path()),
        before,
        "the reopen truncated the torn tail back to the previous prefix"
    );
    assert!(
        fixture
            .warnings
            .iter()
            .any(|warning| warning.contains("never finished being written")),
        "the truncation is reported: {:?}",
        fixture.warnings
    );
    assert!(
        failed
            .to_string()
            .contains("the previous prefix stands and is durable"),
        "{failed}"
    );
    assert!(failed.resumable());
}

/// T-APPEND (e-u): "`write_all` succeeded (full line, newline present) and
/// flush or `sync_data` returned an error". The line is on disk, so the reopen
/// replay shows it — and **the append is never retried**, which is a claim
/// about the bytes and about the primitive count, so both are asserted.
#[test]
fn append_flush_error_after_full_line_reopen_replay_shows_line_and_no_retry() {
    let mut fixture = Fixture::started("flush-error");
    let before = fixture.log_bytes();
    fixture.clear_durability();

    fixture.arm(
        EventSite::Append,
        SubEffectPoint::WrittenFull,
        InjectionMode::ErrorReturn,
    );
    let error = fixture
        .emit(budget_body())
        .expect_err("the flush was made to fail");
    let failed = append_error(&error);

    assert_eq!(failed.outcome, AppendOutcome::Present);
    assert!(
        failed.to_string().contains("committed and durable"),
        "{failed}"
    );

    // The bytes: exactly one more line than before, ending at a commit marker.
    let after = read(&fixture.log_path());
    assert!(after.starts_with(&before), "the prefix was rewritten");
    let appended = &after[before.len()..];
    assert!(appended.ends_with(b"\n"), "the full line, newline included");
    assert_eq!(
        after
            .windows(appended.len())
            .filter(|w| *w == appended)
            .count(),
        1,
        "the line is in the log twice: the append was retried"
    );

    // The primitives: one `write_all` of the whole line, one `flush` attempt,
    // and nothing else. A retry is two of something here even when the file
    // happens to look the same.
    let trace = fixture.durability();
    assert_eq!(
        trace
            .iter()
            .filter(|r| r.step == DurableStep::Wrote)
            .count(),
        1,
        "{trace:?}"
    );
    assert_eq!(
        trace
            .iter()
            .filter(|r| r.step == DurableStep::Flushed)
            .count(),
        0,
        "the (e-u) fault stands in place of the flush: {trace:?}"
    );
    assert_eq!(
        u64::try_from(appended.len()).expect("a test line fits in u64"),
        trace
            .iter()
            .find(|r| r.step == DurableStep::Wrote)
            .expect("one write")
            .len,
        "one `write_all` containing both the JSON and its LF commit marker"
    );

    // The reopen replay is where "shows the line" is established, and it is the
    // protocol's own reopen: a fresh resume agrees with it.
    assert!(resume(&fixture.paths).fold().budget_stop().is_some());
}

/// T-APPEND (e-s): "`sync_data` returned an error **after the data reached the
/// disk**". Indistinguishable from (e-u) to the process, and the interesting
/// half is the one the name states: the command ends **without a stale fold
/// mutation** — the live fold never applied the delta, while the durable log
/// holds the line.
#[test]
fn append_sync_error_reopen_replay_and_end_without_stale_fold_mutation() {
    let mut fixture = Fixture::started("sync-error");
    assert_eq!(
        fixture.fold.budget_stop(),
        None,
        "the state this test is about starts empty"
    );
    fixture.clear_durability();

    fixture.arm(
        EventSite::Append,
        SubEffectPoint::Synced,
        InjectionMode::ErrorReturn,
    );
    let error = fixture
        .emit(budget_body())
        .expect_err("the sync was made to fail");
    let failed = append_error(&error);
    assert_eq!(failed.outcome, AppendOutcome::Present);

    // The data reached the disk before the error: write, flush, sync, in order.
    assert_eq!(
        fixture
            .durability()
            .iter()
            .map(|record| record.step)
            .collect::<Vec<_>>(),
        vec![
            DurableStep::Wrote,
            DurableStep::Flushed,
            DurableStep::SyncedData,
            // The protocol's reopen syncs the surviving prefix.
            DurableStep::SyncedFile,
        ],
        "the (e-s) coordinate is after the sync, not instead of it"
    );

    // No stale fold mutation. The live fold did not apply the delta and never
    // will; the durable prefix did get the line. The two disagree, and that
    // disagreement is the property — a fold that had applied it would agree
    // here and would be indistinguishable from a correct one.
    assert!(fixture.fold.is_poisoned());
    assert_eq!(
        fixture.fold.budget_stop(),
        None,
        "the delta was applied to a fold this process cannot vouch for"
    );
    assert!(
        resume(&fixture.paths).fold().budget_stop().is_some(),
        "and the durable log does hold the line"
    );

    // The command ends. It does not continue even though the prefix shows the
    // line present.
    assert!(!error.wrote_nothing());
    assert!(failed.resumable());
}

/// `append_error_protocol`: "when the barrier's sync fails, the reread is
/// unstable, or the replay refuses, it ends the command **without asserting
/// either** (outcome undetermined …) and still performs no retry, report from
/// memory, cleanup, or fold mutation".
#[test]
fn append_error_with_failed_prefix_sync_reports_undetermined_without_effects() {
    let mut fixture = Fixture::started("undetermined");
    let before = fixture.log_bytes();

    // Both faults at once: the append fails, and so does the barrier the
    // protocol then tries to establish.
    fixture.arm(
        EventSite::Append,
        SubEffectPoint::WrittenFull,
        InjectionMode::ErrorReturn,
    );
    fixture.arm(
        EventSite::OpenLog,
        SubEffectPoint::SyncPrefix,
        InjectionMode::ErrorReturn,
    );
    let error = fixture
        .emit(budget_body())
        .expect_err("the flush was made to fail");
    let failed = append_error(&error);

    match &failed.outcome {
        AppendOutcome::Undetermined { step, detail } => {
            assert_eq!(*step, BarrierStep::SyncPrefix);
            assert!(!detail.is_empty(), "the refusal says what it found");
        }
        other => panic!("a barrier that did not hold asserted an outcome: {other:?}"),
    }
    // Asserting *neither* is the point, so both words are checked absent.
    let rendered = failed.to_string();
    assert!(rendered.contains("undetermined"), "{rendered}");
    assert!(
        !rendered.contains("committed and durable"),
        "it asserted presence: {rendered}"
    );
    assert!(
        !rendered.contains("the previous prefix stands"),
        "it asserted absence: {rendered}"
    );

    // No retry: exactly one line was appended and nothing touched it after.
    let after = read(&fixture.log_path());
    assert!(after.starts_with(&before));
    assert_eq!(
        after.len() - before.len(),
        after[before.len()..].len(),
        "arithmetic sanity for the slice below"
    );
    assert!(after[before.len()..].ends_with(b"\n"));
    assert_eq!(
        after
            .windows(after.len() - before.len())
            .filter(|w| *w == &after[before.len()..])
            .count(),
        1,
        "the append was retried"
    );

    // No effects, and the fold is poisoned rather than mutated.
    assert!(fixture.fold.is_poisoned());
    assert_eq!(fixture.fold.budget_stop(), None);
    assert!(
        fixture.non_event_sites().is_empty(),
        "a fold-derived effect ran: {:?}",
        fixture.non_event_sites()
    );
    assert!(confirmed_absent(&fixture.paths.public.join("report.json")));
    assert!(failed.resumable());

    // The control: the scan can see a fold-derived effect when there is one.
    fixture.drive_a_report();
    assert!(
        fixture
            .non_event_sites()
            .contains(&EffectSiteId::RunDir(RunDirSite::WriteReport)),
        "the absence above was not measurable"
    );
}

/// `append_error_protocol`: "no report, status, question payload, or cleanup is
/// derived from the poisoned fold" — and the reason this is a test of its own
/// is that the legacy engine does exactly that. `Run::drain_and_report` catches
/// the propagated `Err`, calls `self.finish()` on in-memory state, writes the
/// report, and re-returns. Copying that shape here would leave every other test
/// in this file passing.
#[test]
fn append_error_never_triggers_cleanup_or_report_from_memory() {
    let mut fixture = Fixture::started("no-report-from-memory");

    // A reservation held and an invocation running, so the protocol has
    // something to settle and "cancelled" is distinguishable from "there was
    // nothing".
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
        SubEffectPoint::Synced,
        InjectionMode::ErrorReturn,
    );
    let error = fixture
        .emit(budget_body())
        .expect_err("the sync was made to fail");
    let failed = append_error(&error);

    // Nothing outside the Event group ran at all: no cleanup site, no report
    // site, no ref, no container, no spawn. Derived from the harness, so a
    // group added later is covered without editing a list.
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

    // What it *did* do is settle the two process-local ledgers, which is not a
    // report: neither is derived from the fold, and both are obligations of the
    // protocol in their own right.
    assert!(failed.cancelled_reservation);

    // **Obligation (3) is the caller's, and this is the caller.** The report
    // does not exist until the ledger is handed over: `AppendError` has a
    // private witness field and `UncancelledAppend::cancelling` is its only
    // constructor, so a caller that skipped this could not have reached a count
    // to assert. That is the compile-time half; this is the behavioural one.
    let report = match error {
        EmitError::AppendFailed(append) => append.cancelling(&mut fixture.invocations),
        other => panic!("the entered append did not report as one: {other}"),
    };
    assert_eq!(report.cancelled_invocations, 1);
    assert!(
        fixture.reservations.is_empty() && fixture.reservations.balances(),
        "the provisional reservation was left held"
    );
    assert!(
        fixture.invocations.balances() && fixture.invocations.running().is_empty(),
        "an invocation was left running"
    );

    // The control. A `RunDir.WriteReport` driven through the same bundle *is*
    // seen, so the emptiness above measures something.
    fixture.drive_a_report();
    let after = fixture.non_event_sites();
    assert!(
        after.contains(&EffectSiteId::RunDir(RunDirSite::WriteReport)),
        "the scan is blind to the very site the protocol must not reach: {after:?}"
    );
    assert!(confirmed_present(&fixture.paths.public.join("report.json")));
}

/// `refusal_condition`: "any transition, retry, report, or cleanup attempted
/// from a poisoned fold" refuses. INV-20 says the same from the other side: "no
/// completion is applied after the fold is poisoned by an append error".
///
/// The claim is over *every later transition*, so this drives one event of each
/// of the three append sites and asserts all three refuse with the same
/// refusal — and, because "they all refuse" is trivially true of a fixture
/// whose events were never applicable, a control fixture emits the same two
/// non-first events successfully.
#[test]
fn poisoned_fold_refuses_every_later_transition() {
    let mut fixture = Fixture::started("poisoned-fold");
    fixture.arm(
        EventSite::Append,
        SubEffectPoint::Synced,
        InjectionMode::ErrorReturn,
    );
    fixture
        .emit(budget_body())
        .expect_err("the sync was made to fail");
    assert!(fixture.fold.is_poisoned());
    fixture.disarm();

    let sealed = fixture.log_bytes();
    for body in [run_started_body(), budget_body(), pool_body()] {
        let kind = body.kind();
        let error = match fixture.emit(body) {
            Ok(_) => panic!("`{kind}` was folded into a poisoned state"),
            Err(error) => error,
        };
        match &error {
            EmitError::Refused(FoldError::Poisoned) => {}
            other => panic!("`{kind}` was refused for the wrong reason: {other}"),
        }
        assert!(
            error_wrote_nothing(&fixture, &sealed),
            "`{kind}` reached the log"
        );
    }

    // The fold's own answer, directly: a delta cannot even be planned.
    let event = TopologyEvent {
        ts: "2026-08-23T09:41:02Z".to_owned(),
        body: pool_body(),
    };
    assert_eq!(
        fixture
            .fold
            .plan_transition(&event)
            .expect_err("a poisoned fold refuses the transition"),
        FoldError::Poisoned
    );

    // The control: the same two later events apply and append in a run whose
    // fold was never poisoned. Without this, "everything refuses" is also true
    // of a fixture that never had a valid transition to offer.
    let mut healthy = Fixture::started("poisoned-fold-control");
    let before = healthy.log_bytes().len();
    healthy.emit(budget_body()).expect("a budget stop applies");
    healthy.emit(pool_body()).expect("an informational applies");
    assert!(healthy.fold.budget_stop().is_some());
    assert!(healthy.log_bytes().len() > before);
}

/// A helper the loop above reads better with: the log did not move.
fn error_wrote_nothing(fixture: &Fixture, sealed: &[u8]) -> bool {
    fixture.log_bytes() == sealed
}

/// `resume_action`: "the run is NoRunFinished and resumable and the next resume
/// follows the fault row of **the surviving prefix** after its own barrier".
///
/// Two shapes in one test, because "the surviving prefix" is the whole content
/// of the claim: an (e-w) failure leaves the before-append prefix and an (e-s)
/// failure leaves the after-append one, and a resume that followed this
/// process's poisoned fold would produce the *first* answer in both cases.
#[test]
fn resume_after_append_error_follows_surviving_prefix() {
    // (e-w): the torn tail is truncated, so the surviving prefix is the
    // previous one and the resume follows the before-append order.
    let mut torn = Fixture::started("resume-after-torn");
    let before = torn.log_bytes();
    torn.arm(
        EventSite::Append,
        SubEffectPoint::Written,
        InjectionMode::ErrorReturn,
    );
    let error = torn.emit(budget_body()).expect_err("a partial write");
    assert_eq!(append_error(&error).outcome, AppendOutcome::Absent);

    let resumed = resume(&torn.paths);
    assert_eq!(resumed.bytes(), &before[..], "the surviving prefix");
    assert!(resumed.fold().started().is_some(), "the run is still a run");
    assert!(
        resumed.fold().budget_stop().is_none(),
        "the resume followed the after-append order for a line that is not there"
    );
    assert!(
        !resumed.fold().is_poisoned(),
        "a fresh process's fold is clean"
    );

    // (e-s): the line reached the disk, so the surviving prefix includes it and
    // the resume follows the after-append order — from the same in-memory
    // state, which said nothing either way.
    let mut synced = Fixture::started("resume-after-synced");
    let before = synced.log_bytes();
    synced.arm(
        EventSite::Append,
        SubEffectPoint::Synced,
        InjectionMode::ErrorReturn,
    );
    let error = synced.emit(budget_body()).expect_err("a failed sync");
    assert_eq!(append_error(&error).outcome, AppendOutcome::Present);

    let resumed = resume(&synced.paths);
    assert!(
        resumed.bytes().len() > before.len(),
        "the surviving prefix carries the line"
    );
    assert!(
        resumed.fold().budget_stop().is_some(),
        "the resume did not follow the surviving prefix"
    );

    // The two live folds are identical and the two resumed folds are not, which
    // is the shape of the claim: what the next process does is decided by the
    // prefix, never by what this one held.
    assert_eq!(torn.fold.budget_stop(), synced.fold.budget_stop());
    assert!(torn.fold.is_poisoned() && synced.fold.is_poisoned());
}

// ---------------------------------------------------------------------------
// The emit path's own order
// ---------------------------------------------------------------------------
