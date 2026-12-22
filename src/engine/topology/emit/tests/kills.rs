use super::*;
use crate::engine::topology::scaffold::KILL_CHILD_BOUND;

// ---------------------------------------------------------------------------
// The informational append's phases and points, each driven to its recovery
//
// For an append after recovery, the five hook families share one harness.
// Its lock keeps their observations consistent during recording and export.
// ---------------------------------------------------------------------------

/// The `pool_exhausted` line an append stamped at `ts` writes, byte for byte.
fn informational_line(ts: &str) -> Vec<u8> {
    TopologyLine::round_trip(&TopologyEvent {
        ts: ts.to_owned(),
        body: pool_body(),
    })
    .expect("a pool_exhausted survives its own wire format")
    .0
    .committed_bytes()
    .to_vec()
}

/// A started run, and the child killed at `coordinate` while it appends.
///
/// The child must die by the armed abort within `KILL_CHILD_BOUND`. Its exit status
/// is read through `workspace_manager::fixture::died_by_abort`, so a child still
/// running at the bound (killed and reaped there), a child that exits on its own
/// and a child something else ended all fail here, naming the coordinate. The
/// process funnel's `ProcessOutput` could not tell those apart from the abort: on
/// Unix it carries no signal, and the funnel's own terminations at its timeout and
/// its output limit left no code either.
fn kill_the_informational_append(tag: &str, coordinate: &str) -> (Fixture, Vec<u8>) {
    use crate::workspace_manager::fixture::{died_by_abort, run_kill_child_within};

    let fixture = Fixture::started(tag);
    let before = fixture.log_bytes();
    let log = fixture.log_path();
    let status = run_kill_child_within(
        INFORMATIONAL_KILL_CHILD,
        &[
            (INFORMATIONAL_LOG_ENV, log.as_os_str()),
            (
                INFORMATIONAL_COORDINATE_ENV,
                std::ffi::OsStr::new(coordinate),
            ),
        ],
        KILL_CHILD_BOUND,
    );
    assert!(
        status.as_ref().is_some_and(died_by_abort),
        "`{coordinate}`: the kill child did not die by the armed abort within {KILL_CHILD_BOUND:?}: \
         {status:?} (`None` is a child still running at the bound, killed and reaped there)"
    );
    (fixture, before)
}

/// The next open over what the kill left, and the log replayed twice.
#[track_caller]
fn the_next_open_converges(fixture: &Fixture, expected: &[u8], coordinate: &str) -> StablePrefix {
    let prefix = resume(&fixture.paths);
    assert_eq!(
        String::from_utf8_lossy(prefix.bytes()),
        String::from_utf8_lossy(expected),
        "`{coordinate}`: the prefix the next open proves"
    );
    assert_eq!(
        String::from_utf8_lossy(&read(&fixture.log_path())),
        String::from_utf8_lossy(expected),
        "`{coordinate}`"
    );
    let once = TopologyFold::replay(inputs(), prefix.events()).expect("the prefix replays");
    let twice = TopologyFold::replay(inputs(), prefix.events()).expect("the prefix replays again");
    assert_eq!(
        once.state(),
        twice.state(),
        "`{coordinate}`: replay twice equal"
    );
    assert_eq!(prefix.fold().state(), once.state(), "`{coordinate}`");
    prefix
}

pub(super) fn run_a_kill_before_the_informational_append_leaves_the_prefix_and_the_next_process_appends_the_line()
 {
    let (fixture, before) = kill_the_informational_append("informational-before", "before");
    let (mut log, _bytes, mut events, mut fold) =
        the_next_open_converges(&fixture, &before, "before").into_log_and_fold();
    let harness = Arc::new(Mutex::new(HookHarness::new()));
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&harness));
    let mut reservations = Reservations::new();
    let mut warnings = Vec::new();
    emit(
        &RunIdentity {
            run_id: RUN_ID.to_owned(),
            inputs: inputs(),
            committed_first_line_sha256: None,
        },
        &mut EmitState {
            fold: &mut fold,
            log: &mut log,
            events: &mut events,
            reservations: &mut reservations,
            warnings: &mut warnings,
        },
        &FixedClock(INFORMATIONAL_TS),
        pool_body(),
        &mut hooks,
    )
    .expect("the next process performs the append");
    drop(log);
    let appended = [
        before.as_slice(),
        informational_line(INFORMATIONAL_TS).as_slice(),
    ]
    .concat();
    the_next_open_converges(&fixture, &appended, "before, appended");
}

/// Gate 5's strict re-audit, row 116: `Event.AppendInformational` after.
///
/// The line is written and synced, and the process dies at the phase that
/// follows. The tabled action is adoption: the next open proves the prefix
/// with the line in it, replays it twice to equal states, and appends nothing
/// again.
#[test]
fn a_kill_after_the_informational_append_leaves_the_line_the_next_open_adopts() {
    let (fixture, before) = kill_the_informational_append("informational-after", "after");
    let line = [
        before.as_slice(),
        informational_line(INFORMATIONAL_TS).as_slice(),
    ]
    .concat();
    let prefix = the_next_open_converges(&fixture, &line, "after");
    assert_eq!(
        prefix
            .events()
            .last()
            .map(|event| event.body.kind().to_owned()),
        Some("pool_exhausted".to_owned()),
        "the adopted line is the last event of the proven prefix"
    );
}

/// Gate 5's strict re-audit, row 117: `Event.AppendInformational`'s `Written`
/// kill, in both of the durable shapes its one entry tables.
///
/// Torn, the next open truncates the partial line and proves the previous
/// prefix; complete, the next open proves the line. Neither needs a live
/// action, and both replay twice to equal states.
#[test]
fn a_kill_at_the_informational_appends_written_point_converges_on_the_next_open_in_both_shapes() {
    let (fixture, before) =
        kill_the_informational_append("informational-written-torn", "written-torn");
    let torn = read(&fixture.log_path());
    assert!(
        torn.len() > before.len() && torn.last() != Some(&b'\n'),
        "the kill left a partial line after the prefix"
    );
    the_next_open_converges(&fixture, &before, "written-torn");

    let (fixture, before) =
        kill_the_informational_append("informational-written-complete", "written-complete");
    let line = [
        before.as_slice(),
        informational_line(INFORMATIONAL_TS).as_slice(),
    ]
    .concat();
    assert_eq!(read(&fixture.log_path()), line, "the whole line, unsynced");
    the_next_open_converges(&fixture, &line, "written-complete");
}

/// Gate 5's strict re-audit, rows 118 and 119: `Event.AppendInformational`'s
/// `Written` and `WrittenFull` points in error-return mode.
///
/// The tabled action is the append-error protocol with the stable-prefix
/// barrier at its reopen, and `emit` performs it: the fold is poisoned, nothing
/// but the Event group runs, and the barrier decides the outcome — `Absent`
/// for the torn line it truncates, `Present` for the complete line it syncs.
/// The next process's open proves the same prefix and replays it twice; where
/// the line is absent, its append through the handle the barrier hands out
/// lands the line.
pub(super) fn an_error_at_the_informational_append_runs_the_protocol_and_the_next_open_converges(
    point: SubEffectPoint,
    outcome: &AppendOutcome,
    tag: &str,
) {
    let mut fixture = Fixture::started(tag);
    let before = fixture.log_bytes();
    fixture.arm(
        EventSite::AppendInformational,
        point,
        InjectionMode::ErrorReturn,
    );
    let error = fixture
        .emit(pool_body())
        .expect_err("the injected error fails the append");
    let failed = append_error(&error);
    assert_eq!(failed.site, EventSite::AppendInformational, "{tag}");
    assert_eq!(failed.kind, "pool_exhausted", "{tag}");
    assert_eq!(&failed.outcome, outcome, "{tag}: the barrier's answer");
    assert!(fixture.fold.is_poisoned(), "{tag}: the fold is poisoned");
    assert!(
        fixture.non_event_sites().is_empty(),
        "{tag}: nothing outside the Event group ran: {:?}",
        fixture.non_event_sites()
    );
    fixture.disarm();
    let expected = if *outcome == AppendOutcome::Present {
        [
            before.as_slice(),
            informational_line(fixture.clock.0).as_slice(),
        ]
        .concat()
    } else {
        // Keep the original prefix for the next process's append below.
        before.clone()
    };
    let prefix = the_next_open_converges(&fixture, &expected, tag);
    if *outcome == AppendOutcome::Absent {
        let (mut log, _bytes, mut events, mut fold) = prefix.into_log_and_fold();
        let mut hooks = HarnessTopologyHooks::new(Arc::new(Mutex::new(HookHarness::new())));
        let mut reservations = Reservations::new();
        let mut warnings = Vec::new();
        emit(
            &RunIdentity {
                run_id: RUN_ID.to_owned(),
                inputs: inputs(),
                committed_first_line_sha256: None,
            },
            &mut EmitState {
                fold: &mut fold,
                log: &mut log,
                events: &mut events,
                reservations: &mut reservations,
                warnings: &mut warnings,
            },
            &FixedClock(INFORMATIONAL_TS),
            pool_body(),
            &mut hooks,
        )
        .expect("the next process appends the line the torn write lost");
        drop(log);
        let line = [
            before.as_slice(),
            informational_line(INFORMATIONAL_TS).as_slice(),
        ]
        .concat();
        the_next_open_converges(&fixture, &line, tag);
    }
}

/// Gate 5's strict re-audit, row 120: `Event.AppendInformational`'s `Synced`
/// kill. The line is synced and the process dies before the append returns;
/// the next open converges on the prefix with the line in it.
#[test]
fn a_kill_after_the_informational_line_is_synced_converges_on_the_next_open() {
    let (fixture, before) = kill_the_informational_append("informational-synced", "synced");
    let line = [
        before.as_slice(),
        informational_line(INFORMATIONAL_TS).as_slice(),
    ]
    .concat();
    the_next_open_converges(&fixture, &line, "synced");
}

// ---------------------------------------------------------------------------
// The log's open points, each killed and the next open driven over what it left
// ---------------------------------------------------------------------------

/// The child killed at `point` while it opens `path`.
///
/// As for `kill_the_informational_append`: the child must die by the armed abort
/// within `KILL_CHILD_BOUND`, read from its exit status through `died_by_abort`,
/// or this fails naming the point.
fn kill_the_open(path: &Path, point: &str) {
    use crate::workspace_manager::fixture::{died_by_abort, run_kill_child_within};

    let status = run_kill_child_within(
        OPEN_LOG_KILL_CHILD,
        &[
            (OPEN_LOG_PATH_ENV, path.as_os_str()),
            (OPEN_LOG_POINT_ENV, std::ffi::OsStr::new(point)),
        ],
        KILL_CHILD_BOUND,
    );
    assert!(
        status.as_ref().is_some_and(died_by_abort),
        "`{point}`: the kill child did not die by the armed abort within {KILL_CHILD_BOUND:?}: \
         {status:?} (`None` is a child still running at the bound, killed and reaped there)"
    );
}

/// The `run_started` line a run's first append writes, byte for byte.
fn run_started_line() -> Vec<u8> {
    TopologyLine::round_trip(&TopologyEvent {
        ts: "2026-08-23T09:41:02Z".to_owned(),
        body: run_started_body(),
    })
    .expect("a run_started survives its own wire format")
    .0
    .committed_bytes()
    .to_vec()
}

/// Gate 5's audit, row 93: `Event.OpenLog`'s `Create` kill, recovered.
///
/// The kill leaves the log the funnel created, empty; the committed tests
/// assert that shape and never open it again, and the barrier test over a
/// fresh log opens an absent one. The next open over the existing empty log
/// holds the barrier with an empty prefix, syncs it, warns about nothing,
/// replays no event (twice, to equal states) and hands out a handle; the run's
/// first line appended through it is proven by the open after.
#[test]
fn a_kill_after_the_log_is_created_leaves_an_empty_log_whose_next_open_holds_the_barrier() {
    let paths = Scratch::acquire("open-kill-create");
    let path = paths.events();
    assert!(!path.exists(), "no log yet");
    kill_the_open(&path, "create");
    assert!(
        path.is_file(),
        "the log the funnel created survives the kill"
    );
    assert!(read(&path).is_empty(), "and holds nothing");

    let mut hooks = HarnessEventHooks::new(Arc::new(Mutex::new(HookHarness::new())));
    let mut warnings = Vec::new();
    let mut prefix = establish_stable_prefix(&path, inputs(), None, &mut warnings, &mut hooks)
        .expect("the next open holds the barrier over the empty log");
    assert!(prefix.bytes().is_empty(), "the proven prefix is empty");
    assert!(warnings.is_empty(), "nothing is torn: {warnings:?}");
    assert!(
        hooks
            .syncs()
            .iter()
            .any(|record| record.target == SyncTarget::LogFile && record.len == 0),
        "the empty prefix is synced: {:?}",
        hooks.syncs()
    );
    assert!(prefix.events().is_empty(), "no event to replay");
    let once = TopologyFold::replay(inputs(), prefix.events()).expect("the empty prefix replays");
    let twice =
        TopologyFold::replay(inputs(), prefix.events()).expect("the empty prefix replays again");
    assert_eq!(once.state(), twice.state(), "replay twice equal");
    assert!(prefix.fold().started().is_none(), "and nothing folded");

    let (line, _) = TopologyLine::round_trip(&TopologyEvent {
        ts: "2026-08-23T09:41:02Z".to_owned(),
        body: run_started_body(),
    })
    .expect("a run_started survives its own wire format");
    prefix
        .log()
        .append_topology(EventSite::AppendFirst, &line)
        .expect("the handle the barrier hands out appends the run's first line");
    drop(prefix);
    let mut warnings = Vec::new();
    let after = establish_stable_prefix(
        &path,
        inputs(),
        None,
        &mut warnings,
        &mut crate::events::log::NoEventHooks,
    )
    .expect("the open after proves the first line");
    assert_eq!(after.bytes(), line.committed_bytes());
    let once = TopologyFold::replay(inputs(), after.events()).expect("the first line replays");
    let twice =
        TopologyFold::replay(inputs(), after.events()).expect("the first line replays again");
    assert_eq!(once.state(), twice.state(), "replay twice equal");
}

/// Gate 5's audit, row 95: `Event.OpenLog`'s `TruncateTornTail` kill,
/// recovered.
///
/// The log holds a run's `run_started` and a torn line after it. The kill comes
/// once the torn tail is truncated and before the prefix is synced; the
/// committed tests assert the truncated shape and never open it again, and the
/// torn-tail open test opens an untruncated tail. The next open finds nothing
/// torn and warns about nothing, syncs the whole surviving prefix, and the
/// prefix replays twice to equal states.
#[test]
fn a_kill_after_the_torn_tail_is_truncated_leaves_the_prefix_the_next_open_syncs_without_warning() {
    let paths = Scratch::acquire("open-kill-truncate-torn-tail");
    let path = paths.events();
    let prefix = run_started_line();
    crate::workspace_manager::fixture::write_file(
        &path,
        &[prefix.as_slice(), b"{\"ts\":\"2026".as_slice()].concat(),
    );
    kill_the_open(&path, "truncate-torn-tail");
    assert_eq!(
        read(&path),
        prefix,
        "the kill came after the torn tail was truncated"
    );

    let harness = Arc::new(Mutex::new(HookHarness::new()));
    let mut hooks = HarnessEventHooks::new(Arc::clone(&harness));
    let mut warnings = Vec::new();
    let proven = establish_stable_prefix(&path, inputs(), None, &mut warnings, &mut hooks)
        .expect("the next open converges");
    assert!(
        warnings.is_empty(),
        "nothing is torn any more: {warnings:?}"
    );
    assert_eq!(
        proven.bytes(),
        prefix.as_slice(),
        "the whole prefix is proven"
    );
    assert!(
        hooks.syncs().iter().any(|record| record.target == SyncTarget::LogFile
            && record.len == prefix.len() as u64),
        "the whole surviving prefix is synced: {:?}",
        hooks.syncs()
    );
    for mode in [InjectionMode::Kill, InjectionMode::ErrorReturn] {
        assert!(
            !harness
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .reached_point(
                    EffectSiteId::Event(EventSite::OpenLog),
                    SubEffectPoint::TruncateTornTail,
                    mode
                ),
            "and reaches no truncation ({mode:?})"
        );
    }
    let once = TopologyFold::replay(inputs(), proven.events()).expect("the prefix replays");
    let twice = TopologyFold::replay(inputs(), proven.events()).expect("the prefix replays again");
    assert_eq!(once.state(), twice.state(), "replay twice equal");
    assert_eq!(proven.fold().state(), once.state());
}
