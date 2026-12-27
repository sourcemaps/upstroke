// Allowlist placement: the funnel section of `effects/allowlist.toml`, which
// carries this module's review clause. `effect_site_inventory.mechanism` (2).
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use super::premove::PremoveEventLog;
use super::*;
use crate::events::{DesignDefect, EventBody};
use crate::ir::QuestionId;
use crate::util::DurableStep;

#[cfg(test)]
mod append_and_poison;
#[cfg(test)]
mod barrier;
#[cfg(test)]
mod censuses;
#[cfg(test)]
mod fixtures;
#[cfg(test)]
mod sites_and_legacy;

use fixtures::{
    FailAt, LOSSY_AS_READ_BACK, LOSSY_CONSTRUCTED, Witness, after_append_events,
    appended_timestamps, assert_replays_twice_to, commit, digest_of, duration_of, inputs, log_path,
    lossy_duration_attempt, open_grid, replayable_prefix, scratch, seeded_prefix, topology_line,
};

fn defect(question: &str) -> EventBody {
    EventBody::DesignDefect {
        data: DesignDefect {
            question: QuestionId(question.to_owned()),
            context: "context Ünicode".to_owned(),
            answer: "answer".to_owned(),
            attribution: None,
            citation: None,
        },
    }
}

struct Rewrite {
    after_sync: Option<Vec<u8>>,
    after_proof: Option<Vec<u8>>,
    path: PathBuf,
}

impl Rewrite {
    fn after_sync(path: &Path, bytes: &[u8]) -> Self {
        Self {
            after_sync: Some(bytes.to_vec()),
            after_proof: None,
            path: path.to_path_buf(),
        }
    }

    fn after_proof(path: &Path, bytes: &[u8]) -> Self {
        Self {
            after_sync: None,
            after_proof: Some(bytes.to_vec()),
            path: path.to_path_buf(),
        }
    }
}

impl EventHooks for Rewrite {
    fn phase(&mut self, site: EventSite, phase: HookPhase) {
        if site == EventSite::ProvePrefixStable && phase == HookPhase::After {
            if let Some(bytes) = self.after_proof.take() {
                fs::write(&self.path, bytes).expect("rewrite after the proof");
            }
        }
    }

    fn synced(&mut self, _record: &SyncRecord) {
        if let Some(bytes) = self.after_sync.take() {
            fs::write(&self.path, bytes).expect("rewrite after the sync");
        }
    }
}

#[test]
fn the_legacy_open_is_byte_identical_to_the_pre_move_writer() {
    for (name, seed) in open_grid() {
        let moved_tree = scratch("identity-moved");
        let premove_tree = scratch("identity-premove");
        let moved = moved_tree.path().join("events.jsonl");
        let premove = premove_tree.path().join("events.jsonl");
        if let Some(seed) = &seed {
            fs::write(&moved, seed).expect("seed");
            fs::write(&premove, seed).expect("seed");
        }

        let mut moved_warnings = Vec::new();
        let mut premove_warnings = Vec::new();
        let moved_result = EventLog::open(EventSite::LegacyOpenLog, &moved, &mut moved_warnings);
        let premove_result = PremoveEventLog::open(&premove, &mut premove_warnings);
        if let (Ok(moved_log), Ok(premove_log)) = (&moved_result, &premove_result) {
            assert_eq!(
                moved_log.path(),
                moved,
                "{name}: the moved writer kept its path"
            );
            assert_eq!(premove_log.path(), premove, "{name}: and so did the oracle");
        }

        assert_eq!(
            moved_result.is_ok(),
            premove_result.is_ok(),
            "{name}: one opened and the other did not"
        );
        assert_eq!(
            moved_warnings
                .iter()
                .map(|w| w.replace(&moved.display().to_string(), "<log>"))
                .collect::<Vec<_>>(),
            premove_warnings
                .iter()
                .map(|w| w.replace(&premove.display().to_string(), "<log>"))
                .collect::<Vec<_>>(),
            "{name}: the warnings differ"
        );
        assert_eq!(
            fs::read(&moved).expect("moved log"),
            fs::read(&premove).expect("premove log"),
            "{name}: the bytes on disk differ"
        );
    }
}

#[test]
fn the_legacy_append_is_byte_identical_to_the_pre_move_writer() {
    assert_eq!(
        serde_json::to_value(defect("q-1")).expect("fixture")["data"],
        serde_json::json!({
            "question": "q-1",
            "context": "context Ünicode",
            "answer": "answer"
        }),
        "the fixture this test feeds both writers keeps its pre-taxonomy three-field payload"
    );
    let bodies: Vec<EventBody> = vec![
        commit("0f5c1c4", "first"),
        defect("q-1"),
        lossy_duration_attempt(),
        commit("deadbee", "second Ünicode"),
    ];
    assert_ne!(
        LOSSY_CONSTRUCTED, LOSSY_AS_READ_BACK,
        "the lossy fixture must actually be lossy, or it witnesses nothing"
    );
    for (name, seed) in open_grid() {
        let moved_tree = scratch("append-moved");
        let premove_tree = scratch("append-premove");
        let moved = moved_tree.path().join("events.jsonl");
        let premove = premove_tree.path().join("events.jsonl");
        if let Some(seed) = &seed {
            fs::write(&moved, seed).expect("seed");
            fs::write(&premove, seed).expect("seed");
        }
        let mut warnings = Vec::new();
        let mut moved_log = EventLog::open(EventSite::LegacyOpenLog, &moved, &mut warnings)
            .expect("the moved writer opens");
        let mut premove_log =
            PremoveEventLog::open(&premove, &mut warnings).expect("the pre-move writer opens");

        let before = crate::util::rfc3339_utc_now();
        for body in &bodies {
            let moved_event = moved_log
                .append(EventSite::LegacyAppend, body.clone())
                .expect("moved append");
            let premove_event = premove_log.append(body.clone()).expect("premove append");
            assert_eq!(
                moved_event.body, premove_event.body,
                "{name}: the round-tripped bodies differ"
            );
            if matches!(body, EventBody::AttemptFinished { .. }) {
                assert_eq!(
                    duration_of(&moved_event.body),
                    LOSSY_AS_READ_BACK,
                    "{name}: the moved writer returned the constructed duration, \
                     not the one the log will read back"
                );
                assert_eq!(
                    duration_of(&premove_event.body),
                    LOSSY_AS_READ_BACK,
                    "{name}: and the oracle agrees, so this is the shared contract"
                );
            }
        }
        let after = crate::util::rfc3339_utc_now();

        assert_eq!(
            normalize_timestamps(&fs::read(&moved).expect("moved log")),
            normalize_timestamps(&fs::read(&premove).expect("premove log")),
            "{name}: the appended bytes differ"
        );
        for (writer, path) in [("moved", &moved), ("oracle", &premove)] {
            for stamp in appended_timestamps(path, committed_lines(seed.as_ref())) {
                assert!(
                    stamp >= before && stamp <= after,
                    "{name}/{writer}: appended ts `{stamp}` is not a time this \
                     append could have happened at ({before}..={after})"
                );
            }
        }
        let committed_before = committed_lines(seed.as_ref());
        let contents = fs::read(&moved).expect("moved log");
        assert_eq!(
            contents.iter().filter(|byte| **byte == b'\n').count(),
            committed_before + bodies.len(),
            "{name}: the wrong number of committed lines"
        );
        assert_eq!(contents.last(), Some(&b'\n'), "{name}: no commit marker");
    }
}

#[test]
fn a_legacy_open_that_fails_fails_the_way_the_pre_move_writer_did() {
    type Case = (&'static str, fn(&Path) -> PathBuf);
    let cases: &[Case] = &[
        ("a parent directory that does not exist", |dir| {
            dir.join("no-such-directory").join("events.jsonl")
        }),
        ("the path is an existing directory", |dir| {
            let path = dir.join("events.jsonl");
            fs::create_dir_all(&path).expect("a directory where the log goes");
            path
        }),
        ("a read-only file", |dir| {
            let path = dir.join("events.jsonl");
            fs::write(&path, b"{\"ts\":\"2026-08-20T09:41:00Z\"}\n").expect("seed");
            let mut permissions = fs::metadata(&path).expect("metadata").permissions();
            permissions.set_readonly(true);
            fs::set_permissions(&path, permissions).expect("make it read-only");
            path
        }),
        ("a read-only file with a torn tail", |dir| {
            let path = dir.join("events.jsonl");
            fs::write(&path, b"{\"ts\":\"2026-08-20T09:41:00Z\"}\n{\"ts\"").expect("seed");
            let mut permissions = fs::metadata(&path).expect("metadata").permissions();
            permissions.set_readonly(true);
            fs::set_permissions(&path, permissions).expect("make it read-only");
            path
        }),
    ];

    let mut failed = 0_usize;
    let mut unexercisable = Vec::new();
    for (name, build) in cases {
        let moved_tree = scratch("open-fail-moved");
        let premove_tree = scratch("open-fail-premove");
        let moved = build(moved_tree.path());
        let premove = build(premove_tree.path());

        let mut moved_warnings = Vec::new();
        let mut premove_warnings = Vec::new();
        let moved_result = EventLog::open(EventSite::LegacyOpenLog, &moved, &mut moved_warnings);
        let premove_result = PremoveEventLog::open(&premove, &mut premove_warnings);

        assert_eq!(
            moved_result.is_err(),
            premove_result.is_err(),
            "{name}: one writer failed and the other did not"
        );
        let (Err(moved_error), Err(premove_error)) = (&moved_result, &premove_result) else {
            unexercisable.push(*name);
            continue;
        };
        assert_eq!(
            std::mem::discriminant(moved_error),
            std::mem::discriminant(premove_error),
            "{name}: the moved writer returns a different UpstrokeError variant \
             than the pre-move one did ({moved_error:?} vs {premove_error:?})"
        );
        assert!(
            matches!(premove_error, UpstrokeError::Io { .. }),
            "{name}: the frozen oracle's legacy open contract is UpstrokeError::Io: \
             {premove_error:?}"
        );
        assert!(
            matches!(moved_error, UpstrokeError::Io { .. }),
            "{name}: the moved writer must keep it: {moved_error:?}"
        );
        assert_eq!(
            moved_error
                .to_string()
                .replace(&moved.display().to_string(), "<log>"),
            premove_error
                .to_string()
                .replace(&premove.display().to_string(), "<log>"),
            "{name}: the rendered errors differ"
        );
        assert!(
            moved_error
                .to_string()
                .contains(&moved.display().to_string()),
            "{name}: the error must name the log: {moved_error}"
        );
        assert!(
            moved_warnings.is_empty() && premove_warnings.is_empty(),
            "{name}: a failed open warns about nothing"
        );
        failed += 1;
    }

    assert!(
        failed >= 2,
        "at least two cells must really fail, or this grid compares two `Ok`s: \
         {failed} of {} (unexercisable here: {unexercisable:?})",
        cases.len()
    );
    assert_eq!(cases.len(), 4, "four failing-path shapes");
}

fn committed_lines(seed: Option<&Vec<u8>>) -> usize {
    seed.map(|bytes| bytes.iter().filter(|byte| **byte == b'\n').count())
        .unwrap_or(0)
}

fn normalize_timestamps(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_ref();
    while let Some(start) = rest.find("\"ts\":\"") {
        let (before, after) = rest.split_at(start + "\"ts\":\"".len());
        out.push_str(before);
        let end = after.find('"').expect("a ts value is a closed string");
        out.push_str("<ts>");
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

#[test]
fn the_legacy_open_performs_none_of_the_syncs_the_pre_move_open_did_not() {
    assert!(
        EventSite::LegacyOpenLog.sub_effects().is_empty(),
        "the frozen inventory gives the legacy open no points"
    );
    assert!(EventSite::LegacyAppend.sub_effects().is_empty());

    let path = log_path("legacy-no-sync");
    fs::write(&path, b"{\"a\":1}\ntorn").expect("seed");
    let mut witness = Witness::default();
    let mut warnings = Vec::new();
    let mut log =
        EventLog::open_hooked(EventSite::LegacyOpenLog, &path, &mut warnings, &mut witness)
            .expect("legacy open");
    log.append_hooked(EventSite::LegacyAppend, commit("a", "m"), &mut witness)
        .expect("legacy append");

    assert_eq!(warnings.len(), 1, "the torn tail is still warned about");
    assert!(
        witness.ledger.is_empty(),
        "the legacy path synced through the ledger: {:?}",
        witness.ledger
    );
    assert_eq!(
        witness
            .phases
            .iter()
            .filter(|(site, _)| *site == EventSite::LegacyOpenLog)
            .count(),
        2,
        "both hook phases still exist for the legacy open"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_real_write_failure_is_attempted_once_poisons_the_handle_and_is_not_retried() {
    assert!(
        Path::new("/dev/full").exists(),
        "this host has no always-failing device, so nothing here is measured"
    );
    let tree = scratch("real-enospc");
    let dir = tree.path();
    let path = dir.join("events.jsonl");
    std::os::unix::fs::symlink("/dev/full", &path).expect("symlink");

    let mut warnings = Vec::new();
    let mut witness = Witness::default().recording_durability();
    let mut log =
        EventLog::open(EventSite::LegacyOpenLog, &path, &mut warnings).expect("the device opens");
    let before = witness.durability.records().len();

    let error = log
        .append_hooked(EventSite::LegacyAppend, commit("a", "first"), &mut witness)
        .expect_err("every write to /dev/full returns ENOSPC");
    assert!(
        matches!(error, UpstrokeError::Io { .. }),
        "a real failure keeps the exact error the pre-move writer returned: {error}"
    );

    let recorded = witness.durability.records();
    let attempts: Vec<_> = recorded[before..]
        .iter()
        .filter(|record| record.step == DurableStep::Wrote)
        .collect();
    assert_eq!(
        attempts.len(),
        1,
        "one primitive attempt and one error, never a retry: {attempts:?}"
    );
    assert!(
        !witness
            .durability
            .steps()
            .contains(&DurableStep::SyncedData),
        "and nothing past the failed write ran"
    );
    assert_eq!(
        log.poisoned_at(),
        Some(SubEffectPoint::Written),
        "the handle is poisoned at the point the real failure reached"
    );
    assert_eq!(
        log.poisoned_site(),
        Some(EventSite::LegacyAppend),
        "and names the site the failing append was made at"
    );
    let later = log
        .append_hooked(EventSite::LegacyAppend, commit("b", "second"), &mut witness)
        .expect_err("a poisoned handle refuses");
    assert!(
        later.to_string().contains(POISONED_PREFIX),
        "the refusal is the poison, not a second attempt: {later}"
    );
    let after_refusal = witness.durability.records();
    assert_eq!(
        after_refusal[before..]
            .iter()
            .filter(|record| record.step == DurableStep::Wrote)
            .count(),
        1,
        "and the refusal reached no primitive"
    );
}

#[test]
fn open_truncates_the_torn_tail_before_it_syncs_and_syncs_the_shortened_length() {
    let path = log_path("truncate-then-sync");
    let complete = b"{\"a\":1}\n".len() as u64;
    fs::write(&path, b"{\"a\":1}\nthis tail was never finished").expect("seed");
    let full = fs::metadata(&path).expect("metadata").len();
    assert!(full > complete, "the fixture really is torn");

    let mut warnings = Vec::new();
    let mut witness = Witness::default().recording_durability();
    let _log = EventLog::open_hooked(EventSite::OpenLog, &path, &mut warnings, &mut witness)
        .expect("reopen");

    let records = witness.durability.records();
    let expected: Vec<DurableStep> = vec![
        DurableStep::Truncated,
        DurableStep::SyncedFile,
        DurableStep::SyncedDirectory,
    ];
    assert_eq!(
        witness.steps(),
        expected,
        "truncate, then sync the surviving prefix, then its directory: {records:?}"
    );
    for record in &records {
        assert_eq!(
            record.len, complete,
            "every step of the barrier is about the SHORTENED length ({complete}), not the \
             pre-normalized {full}: {record:?}"
        );
    }
    assert_eq!(
        fs::metadata(&path).expect("metadata").len(),
        complete,
        "and the file itself agrees with the ledger"
    );
}

#[test]
fn open_fsyncs_the_directory_when_it_creates_the_log_and_after_a_truncation() {
    let expected_directory_syncs = 1;

    let created = log_path("dir-fsync-create");
    let mut witness = Witness::default();
    let mut warnings = Vec::new();
    EventLog::open_hooked(EventSite::OpenLog, &created, &mut warnings, &mut witness)
        .expect("create");
    assert_eq!(
        witness.directory_syncs().len(),
        expected_directory_syncs,
        "creating the log fsyncs its directory on this platform"
    );
    assert_eq!(witness.directory_syncs(), vec![SubEffectPoint::Create]);

    let torn = log_path("dir-fsync-truncate");
    fs::write(&torn, b"{\"a\":1}\nhalf").expect("seed");
    let mut witness = Witness::default();
    let mut warnings = Vec::new();
    EventLog::open_hooked(EventSite::OpenLog, &torn, &mut warnings, &mut witness).expect("reopen");
    assert_eq!(
        witness.directory_syncs().len(),
        expected_directory_syncs,
        "a truncation changed the length, so the directory is synced too"
    );
    assert_eq!(witness.directory_syncs(), vec![SubEffectPoint::SyncPrefix]);

    let untouched = log_path("dir-fsync-untouched");
    fs::write(&untouched, b"{\"a\":1}\n").expect("seed");
    let mut witness = Witness::default();
    let mut warnings = Vec::new();
    EventLog::open_hooked(EventSite::OpenLog, &untouched, &mut warnings, &mut witness)
        .expect("reopen");
    assert!(
        witness.directory_syncs().is_empty(),
        "nothing changed the directory, so nothing syncs it"
    );
    assert_eq!(witness.file_syncs().len(), 1);
}

#[test]
fn a_torn_tail_is_truncated_on_open_with_a_warning_at_both_open_sites() {
    for site in [EventSite::OpenLog, EventSite::LegacyOpenLog] {
        let path = log_path(&format!("torn-{}", site.name()));
        fs::write(&path, b"{\"a\":1}\n{\"b\":2 unfinished").expect("seed");
        let mut warnings = Vec::new();
        let log = EventLog::open(site, &path, &mut warnings).expect("open");
        assert_eq!(fs::read(&path).expect("log"), b"{\"a\":1}\n");
        assert_eq!(warnings.len(), 1, "one warning at {}", site.name());
        assert!(
            warnings[0].contains("discarded 17 trailing byte(s)"),
            "the warning counts the bytes: {}",
            warnings[0]
        );
        assert_eq!(log.opened_at(), site);
    }
}

/// The log lies in the checkout, so what stands there is the run's only when its first line is
/// the one the commit record names. Any other file is refused as it was found.
#[test]
fn a_committed_opening_is_proved_before_a_torn_replacement_is_cut() {
    let (path, run) = replayable_prefix("committed-opening");
    let recorded = first_line_digest(&run);
    let open = |found: &[u8]| {
        fs::write(&path, found).expect("seed");
        let mut warnings = Vec::new();
        let opened = establish_stable_prefix(
            &path,
            inputs(),
            recorded.as_deref(),
            &mut warnings,
            &mut NoEventHooks,
        );
        let left = fs::read(&path).expect("the log");
        (opened.map(|_| ()), warnings, left)
    };
    let tail = b"{\"b\":2 unfinished".as_slice();
    let foreign = [b"{\"a\":1}\n".as_slice(), tail].concat();
    let unfinished = run.strip_suffix(b"\n").expect("one committed line");
    for (found, says) in [
        (foreign.as_slice(), "the committed first line digests"),
        (tail, "has no committed first line"),
        (unfinished, "has no committed first line"),
    ] {
        let (opened, warnings, left) = open(found);
        let error = opened.expect_err("a log the commit record does not name is refused");
        assert!(left == found, "the refused open changed the log: {error}");
        assert_eq!(error.step, BarrierStep::ProvePrefixStable);
        assert!(error.detail.contains(says), "{error}");
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    let (opened, warnings, left) = open(&[run.as_slice(), tail].concat());
    opened.expect("the control: the run's own log opens");
    assert!(
        left == run && warnings.len() == 1,
        "the control: its torn tail is cut and reported: {warnings:?}"
    );
}

/// Once the log is open for appending, puts a copy in its place and changes the opened file.
struct Exchange(Option<(PathBuf, PathBuf)>);

impl EventHooks for Exchange {
    fn synced(&mut self, _record: &SyncRecord) {
        if let Some((path, opened)) = self.0.take() {
            let mut bytes = fs::read(&path).expect("the log");
            fs::rename(&path, &opened).expect("move the opened log aside");
            fs::write(&path, &bytes).expect("a copy in its place");
            bytes[0] = b'[';
            fs::write(&opened, bytes).expect("change the opened log");
        }
    }
}

/// The next event goes into the opened file, so that one is proved, whatever its path names by
/// then.
#[test]
fn the_stable_prefix_is_proved_through_the_append_handle() {
    let (path, run) = replayable_prefix("append-handle");
    let mut exchange = Exchange(Some((path.to_path_buf(), path.with_extension("opened"))));
    let error = establish_stable_prefix(
        &path,
        inputs(),
        first_line_digest(&run).as_deref(),
        &mut Vec::new(),
        &mut exchange,
    )
    .expect_err("the opened log is not the one that was synced");
    assert!(
        exchange.0.is_none() && fs::read(&path).expect("the path") == run,
        "the premise: the path names the bytes that were synced"
    );
    assert_eq!(error.step, BarrierStep::ProvePrefixStable);
    assert!(error.detail.contains("at byte 0"), "{error}");
}

/// Once the log is synced, moves it aside unchanged and puts other bytes in its place.
struct Renamed(Option<(PathBuf, PathBuf, Vec<u8>)>);

impl EventHooks for Renamed {
    fn synced(&mut self, _record: &SyncRecord) {
        if let Some((path, opened, named)) = self.0.take() {
            fs::rename(&path, &opened).expect("move the opened log aside");
            fs::write(&path, named).expect("other bytes in its place");
        }
    }
}

/// Later readers find the log by its name, so the name must still lead to what was synced.
#[test]
fn the_public_name_still_names_the_synced_prefix() {
    let (path, run) = replayable_prefix("public-name");
    let recorded = first_line_digest(&run);
    let whole = [run.as_slice(), topology_line(1).committed_bytes()].concat();
    fs::write(&path, &whole).expect("a second committed line");
    let establish = |hooks: &mut dyn EventHooks| {
        establish_stable_prefix(&path, inputs(), recorded.as_deref(), &mut Vec::new(), hooks)
            .map(|_| ())
    };
    establish(&mut NoEventHooks).expect("the control: an unchanged log opens");

    let opened = path.with_extension("opened");
    let mut renamed = Renamed(Some((path.to_path_buf(), opened.clone(), run.clone())));
    let error = establish(&mut renamed).expect_err("the path names a shorter log");
    assert_eq!(error.step, BarrierStep::ProvePrefixStable);
    let lengths = format!(
        "the reread is {} byte(s) where the prefix synced at open was {}",
        run.len(),
        whole.len()
    );
    assert!(error.detail.contains(&lengths), "{error}");
    assert!(
        fs::read(&opened).expect("the opened log") == whole
            && fs::read(&path).expect("the named log") == run,
        "the refusal changed one of the two logs"
    );
}

/// The cut opens the log again. When that open finds other bytes, neither file is cut.
#[test]
fn a_changed_cut_handle_keeps_its_bytes() {
    let (path, run) = replayable_prefix("changed-cut");
    let recorded = first_line_digest(&run).expect("one committed line");
    let torn = [run.as_slice(), b"{\"b\":2 unfinished"].concat();
    let aside = path.with_extension("aside");
    let open = |other: &[u8]| {
        fs::write(&path, &torn).expect("a torn log");
        let other = std::cell::Cell::new(Some(other));
        let mut warnings = Vec::new();
        let mut witness = Witness::default().recording_durability();
        let opened = EventLog::open_funnel(
            EventSite::OpenLog,
            &path,
            Some(&recorded),
            &mut warnings,
            &mut witness,
            |options, path| {
                if let Some(other) = other.take() {
                    fs::rename(path, &aside)?;
                    fs::write(path, other)?;
                }
                options.open(path)
            },
        );
        (opened.map(|(_, prefix)| prefix), warnings, witness.steps())
    };
    let tail = b"{\"c\":3 unfinished".as_slice();
    for other in [
        [run.as_slice(), tail].concat(),
        [torn.as_slice(), tail].concat(),
        [b"{\"a\":1}\n", tail].concat(),
    ] {
        let (opened, warnings, steps) = open(&other);
        let (step, error) = opened.expect_err("the cut found other bytes");
        assert_eq!(step, BarrierStep::ProvePrefixStable, "{error}");
        assert!(warnings.is_empty() && steps.is_empty(), "{warnings:?}");
        assert!(
            fs::read(&aside).expect("the log read first") == torn
                && fs::read(&path).expect("the log in its place") == other,
            "the refusal changed one of the two logs: {error}"
        );
    }

    let (opened, warnings, steps) = open(&torn);
    assert_eq!(opened.expect("the control: the same bytes are cut"), run);
    assert_eq!(fs::read(&path).expect("the log"), run);
    assert_eq!(
        steps,
        [
            DurableStep::Truncated,
            DurableStep::SyncedFile,
            DurableStep::SyncedDirectory
        ]
    );
    match warnings.as_slice() {
        [warning] => assert!(
            warning.contains("discarded 17 trailing byte(s)"),
            "{warning}"
        ),
        other => panic!("one cut gives one warning: {other:?}"),
    }

    fs::remove_file(&path).expect("remove the log");
    establish_stable_prefix(
        &path,
        inputs(),
        Some(&recorded),
        &mut Vec::new(),
        &mut NoEventHooks,
    )
    .expect_err("a run with a commit record has a log");
    assert!(!path.exists(), "the refusal put a new log there");
}

/// Refuses an open through which a byte already written could change, as an append-only file does.
/// It tries the options on a copy.
fn append_only(options: &OpenOptions, path: &Path) -> std::io::Result<File> {
    let copy = path.with_extension("copy");
    let written = fs::read(path)?;
    fs::write(&copy, &written)?;
    let mut tried = options.open(&copy)?;
    tried.seek(SeekFrom::Start(0))?;
    tried.write_all(b"!")?;
    if fs::read(&copy)?.starts_with(&written) {
        return options.open(path);
    }
    Err(std::io::Error::other("an open for overwriting"))
}

/// An append-only log takes every event. Only a torn tail needs an open that can overwrite.
#[test]
fn a_clean_log_never_requests_overwrite_access() {
    let (path, run) = replayable_prefix("append-only");
    let recorded = first_line_digest(&run).expect("one committed line");
    let routes = [None, Some(recorded.as_str())];
    let open = |committed: Option<&str>| {
        EventLog::open_funnel(
            EventSite::OpenLog,
            &path,
            committed,
            &mut Vec::new(),
            &mut NoEventHooks,
            append_only,
        )
    };
    for committed in routes {
        let (mut log, _) = open(committed).expect("a clean log opens without it");
        log.append_topology(EventSite::Append, &topology_line(1))
            .expect("and takes an event");
    }
    for committed in routes {
        let torn = [run.as_slice(), b"{\"b\":2 unfinished"].concat();
        fs::write(&path, &torn).expect("a torn log");
        let (step, error) = open(committed).expect_err("the control: the cut asks for it");
        assert_eq!(step, BarrierStep::OpenLog);
        assert!(error.to_string().contains("for overwriting"), "{error}");
        assert!(fs::read(&path).expect("the log") == torn, "{error}");
    }
}

#[test]
fn an_injected_sync_failure_at_open_names_syncprefix_and_hands_out_no_handle() {
    let path = log_path("sync-fails");
    fs::write(&path, b"{\"a\":1}\n").expect("seed");
    let mut failing = FailAt::error(SubEffectPoint::SyncPrefix);
    let mut warnings = Vec::new();

    let refused = EventLog::open_hooked(EventSite::OpenLog, &path, &mut warnings, &mut failing)
        .expect_err("a SyncPrefix error refuses the open");
    assert!(
        refused
            .to_string()
            .contains(SubEffectPoint::SyncPrefix.name()),
        "the error names the point: {refused}"
    );
    assert!(
        refused.to_string().contains(INJECTED_PREFIX),
        "and says it was simulated: {refused}"
    );
    assert_eq!(failing.fired, 1, "the coordinate fired exactly once");
    assert!(
        failing.ledger.is_empty(),
        "the coordinate is before the sync, so nothing was made durable"
    );

    let mut failing = FailAt::error(SubEffectPoint::SyncPrefix);
    let error = establish_stable_prefix(&path, inputs(), None, &mut warnings, &mut failing)
        .expect_err("the barrier does not hold");
    assert_eq!(error.step, BarrierStep::SyncPrefix);
    assert!(
        error.to_string().contains("Event.OpenLog.SyncPrefix"),
        "the barrier error names the step: {error}"
    );
}

#[test]
fn every_open_point_is_offered_in_every_mode_the_frozen_inventory_declares() {
    let points = EventSite::OpenLog.sub_effects();
    assert_eq!(
        points,
        &[
            SubEffectPoint::Create,
            SubEffectPoint::TruncateTornTail,
            SubEffectPoint::SyncPrefix
        ],
        "the frozen inventory's three open points, in its order"
    );

    let mut offered = Vec::new();
    for (tag, seed) in [
        ("create", None),
        ("truncate", Some(b"{\"a\":1}\nhalf".to_vec())),
    ] {
        let path = log_path(&format!("offers-{tag}"));
        if let Some(seed) = seed {
            fs::write(&path, seed).expect("seed");
        }
        let mut witness = Witness::default();
        let mut warnings = Vec::new();
        EventLog::open_hooked(EventSite::OpenLog, &path, &mut warnings, &mut witness)
            .expect("open");
        offered.extend(witness.offered.iter().copied());
    }

    for point in points {
        for mode in point.modes() {
            assert!(
                offered
                    .iter()
                    .any(|(site, offered, offered_mode)| *site == EventSite::OpenLog
                        && offered == point
                        && offered_mode == mode),
                "`Event.OpenLog` never offered `{point}` in {mode:?} mode"
            );
        }
    }
    assert_eq!(offered.len(), 8, "and offered nothing else: {offered:?}");
}

#[derive(Debug)]
struct KillAt {
    point: SubEffectPoint,
    shape: WrittenShape,
}

impl EventHooks for KillAt {
    fn point(&mut self, _site: EventSite, point: SubEffectPoint, mode: InjectionMode) -> Injection {
        if point == self.point && mode == InjectionMode::Kill {
            Injection::Kill
        } else {
            Injection::Proceed
        }
    }

    fn written_kill_shape(&mut self, _site: EventSite) -> WrittenShape {
        self.shape
    }
}

const KILL_CASES: &[(&str, SubEffectPoint, WrittenShape)] = &[
    ("create", SubEffectPoint::Create, WrittenShape::Complete),
    (
        "truncate-torn-tail",
        SubEffectPoint::TruncateTornTail,
        WrittenShape::Complete,
    ),
    (
        "sync-prefix",
        SubEffectPoint::SyncPrefix,
        WrittenShape::Complete,
    ),
    ("written-torn", SubEffectPoint::Written, WrittenShape::Torn),
    (
        "written-complete",
        SubEffectPoint::Written,
        WrittenShape::Complete,
    ),
    ("synced", SubEffectPoint::Synced, WrittenShape::Complete),
];

fn kill_at(case: &str, point: SubEffectPoint, path: &Path) -> Vec<u8> {
    let helper = format!(
        "{}::event_funnel_kill_helper",
        module_path!()
            .split_once("::")
            .expect("this module is not the crate root")
            .1
    );
    let output = std::process::Command::new(std::env::current_exe().expect("the test executable"))
        .args([helper.as_str(), "--ignored", "--exact"])
        .env(KILL_CASE_ENV, case)
        .env(KILL_LOG_ENV, path)
        .output()
        .unwrap_or_else(|error| panic!("{case}: spawning the helper: {error}"));

    assert!(
        !output.status.success(),
        "{case}: the helper exited cleanly, so the kill at `{}` never fired",
        point.name()
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains("panicked at"),
        "{case}: the helper panicked rather than aborting, so what is on disk is not what a kill \
         leaves:\n{stderr}"
    );
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(
            output.status.signal(),
            Some(libc::SIGABRT),
            "{case}: a kill is an abort, and this child died some other way"
        );
    }
    #[cfg(not(unix))]
    {
        assert_ne!(
            output.status.code(),
            Some(101),
            "{case}: 101 is the harness's panic status, not an abort"
        );
    }
    fs::read(path).expect("the log the killed process left")
}

const KILL_CASE_ENV: &str = "UPSTROKE_EVENT_FUNNEL_KILL";
const KILL_LOG_ENV: &str = "UPSTROKE_EVENT_FUNNEL_KILL_LOG";

#[test]
#[ignore = "subprocess helper"]
fn event_funnel_kill_helper() {
    let Ok(case) = std::env::var(KILL_CASE_ENV) else {
        return;
    };
    let path = PathBuf::from(std::env::var_os(KILL_LOG_ENV).expect("the parent names the log"));
    let (_, point, shape) = KILL_CASES
        .iter()
        .find(|(name, _, _)| *name == case)
        .unwrap_or_else(|| panic!("the parent named a case this helper does not have: {case}"));

    let mut warnings = Vec::new();
    let mut kill = KillAt {
        point: *point,
        shape: *shape,
    };
    if EventSite::OpenLog.sub_effects().contains(point) {
        let _ = EventLog::open_hooked(EventSite::OpenLog, &path, &mut warnings, &mut kill);
    } else {
        let mut log = EventLog::open(EventSite::OpenLog, &path, &mut warnings).expect("open");
        let _ = log.append_topology_hooked(EventSite::Append, &topology_line(1), &mut kill);
    }
    std::process::exit(0);
}

#[test]
fn a_kill_at_each_open_point_leaves_the_shape_the_packet_tables() {
    let prefix = topology_line(0).committed_bytes().to_vec();
    let torn = [prefix.clone(), b"{\"ts\":\"2026".to_vec()].concat();

    let created = log_path("kill-create");
    let after = kill_at("create", SubEffectPoint::Create, &created);
    assert!(
        created.exists(),
        "the log the funnel created did not survive the kill"
    );
    assert!(
        after.is_empty(),
        "a created log holds no events yet: {after:?}"
    );

    let truncated = log_path("kill-truncate-torn-tail");
    fs::write(&truncated, &torn).expect("seed a torn tail");
    let after = kill_at(
        "truncate-torn-tail",
        SubEffectPoint::TruncateTornTail,
        &truncated,
    );
    assert_eq!(
        after, prefix,
        "the point's claim is that the unterminated line *was* truncated before the handle"
    );

    let unsynced = log_path("kill-sync-prefix");
    fs::write(&unsynced, &prefix).expect("seed a complete prefix");
    let after = kill_at("sync-prefix", SubEffectPoint::SyncPrefix, &unsynced);
    assert_eq!(
        after, prefix,
        "a kill at SyncPrefix leaves the prefix exactly as it found it"
    );
    let mut warnings = Vec::new();
    let mut witness = Witness::default();
    EventLog::open_hooked(EventSite::OpenLog, &unsynced, &mut warnings, &mut witness)
        .expect("the next open repeats the barrier");
    assert_eq!(
        witness.file_syncs(),
        vec![prefix.len() as u64],
        "\"the next open repeats the barrier\": it syncs the whole surviving prefix"
    );
    assert!(warnings.is_empty(), "nothing was torn: {warnings:?}");

    let (replayable, seeded) = replayable_prefix("kill-sync-prefix-replayable");
    let after = kill_at("sync-prefix", SubEffectPoint::SyncPrefix, &replayable);
    assert_eq!(
        after, seeded,
        "a kill at SyncPrefix leaves a run's prefix exactly as it found it"
    );
    let mut warnings = Vec::new();
    let recovered = establish_stable_prefix(
        &replayable,
        inputs(),
        None,
        &mut warnings,
        &mut NoEventHooks,
    )
    .expect("the next open repeats the barrier over the run's prefix");
    assert_eq!(recovered.bytes(), &seeded[..]);
    assert_replays_twice_to(&replayable, recovered.fold());
}

#[test]
fn a_kill_at_each_append_point_leaves_the_shape_the_packet_tables() {
    let seed = topology_line(0).committed_bytes().to_vec();
    assert_eq!(
        seed.last(),
        Some(&b'\n'),
        "the previous prefix is committed"
    );
    let line = topology_line(1).committed_bytes().to_vec();

    let append_cases: Vec<&(&str, SubEffectPoint, WrittenShape)> = KILL_CASES
        .iter()
        .filter(|(_, point, _)| !EventSite::OpenLog.sub_effects().contains(point))
        .collect();
    assert_eq!(append_cases.len(), 3, "the three append-point cells");

    let mut durable = Vec::new();
    for (case, point, shape) in append_cases {
        let path = log_path(&format!("kill-{case}"));
        fs::write(&path, &seed).expect("seed the previous prefix");
        let after = kill_at(case, *point, &path);

        assert!(
            after.starts_with(&seed),
            "{case}: the previous prefix did not survive"
        );
        let appended = &after[seed.len()..];
        match shape {
            WrittenShape::Torn => {
                assert!(!appended.is_empty(), "{case}: nothing was written at all");
                assert_ne!(
                    after.last(),
                    Some(&b'\n'),
                    "{case}: `Written`'s torn entry leaves a line with no commit marker"
                );
                assert!(
                    line.starts_with(appended),
                    "{case}: the torn bytes are not a prefix of the line being written"
                );
            }
            WrittenShape::Complete => {
                assert_eq!(
                    appended, line,
                    "{case}: the whole newline-terminated line is what this entry leaves"
                );
            }
        }

        let mut warnings = Vec::new();
        let reopened = EventLog::open(EventSite::OpenLog, &path, &mut warnings).expect("reopen");
        drop(reopened);
        let normalized = fs::read(&path).expect("the log after the next open");
        match shape {
            WrittenShape::Torn => {
                assert_eq!(
                    normalized, seed,
                    "{case}: \"truncated on the next open, previous prefix\""
                );
                assert_eq!(warnings.len(), 1, "{case}: and warned about it");
                assert!(
                    warnings[0].contains("never finished being written"),
                    "{case}: {}",
                    warnings[0]
                );
            }
            WrittenShape::Complete => {
                assert_eq!(
                    normalized, after,
                    "{case}: a committed line is not a torn tail and is not truncated"
                );
                assert!(warnings.is_empty(), "{case}: {warnings:?}");
            }
        }
        durable.push(normalized);
    }

    assert_eq!(durable.len(), 3);
    assert_ne!(durable[0], durable[1], "torn and complete are not the same");
    assert_eq!(
        durable[1], durable[2],
        "a complete-unsynced line and a synced one are indistinguishable to the next reader"
    );
}

#[test]
fn an_unstable_reread_refuses_naming_prove_prefix_stable_and_hands_out_no_handle() {
    let committed = b"{\"ts\":\"2026-08-20T09:41:02Z\",\"event\":\"defer_wait_elapsed\",\"data\":{\"waited_ms\":1500,\"round\":1}}\n";
    let mut a_byte = committed.to_vec();
    let position = a_byte.len() - 4;
    a_byte[position] = b'9';
    let mut longer = committed.to_vec();
    longer.extend_from_slice(committed);
    let mut torn_again = committed.to_vec();
    torn_again.extend_from_slice(b"{\"ts\"");

    let cases: &[(&str, Vec<u8>, &str)] = &[
        (
            "a torn tail reappeared",
            torn_again,
            "does not end at a commit marker",
        ),
        (
            "the length changed",
            longer,
            "byte(s) where the prefix synced at open was",
        ),
        (
            "a byte changed",
            a_byte,
            "differs from the prefix synced at open at byte",
        ),
    ];
    assert_eq!(
        cases
            .iter()
            .map(|(_, bytes, _)| bytes.len())
            .collect::<BTreeSet<_>>()
            .len(),
        3,
        "three cells, three distinct rewritten lengths"
    );

    for (name, rewritten, expected) in cases {
        let path = log_path(&format!("unstable-{}", name.replace(' ', "-")));
        fs::write(&path, committed).expect("seed");
        let mut warnings = Vec::new();
        let mut rewriter = Rewrite::after_sync(&path, rewritten);
        let error = establish_stable_prefix(&path, inputs(), None, &mut warnings, &mut rewriter)
            .expect_err("an unstable reread refuses");
        assert_eq!(
            error.step,
            BarrierStep::ProvePrefixStable,
            "{name}: the wrong step"
        );
        assert!(
            error.detail.contains(expected),
            "{name}: the detail says which clause failed: {}",
            error.detail
        );
        assert!(
            error
                .to_string()
                .contains("No append handle was handed out"),
            "{name}: {error}"
        );
    }

    let details: BTreeSet<String> = cases
        .iter()
        .map(|(_, rewritten, _)| {
            let path = log_path("unstable-detail");
            fs::write(&path, committed).expect("seed");
            let mut warnings = Vec::new();
            let mut rewriter = Rewrite::after_sync(&path, rewritten);
            establish_stable_prefix(&path, inputs(), None, &mut warnings, &mut rewriter)
                .expect_err("unstable")
                .detail
        })
        .collect();
    assert_eq!(
        details.len(),
        3,
        "three clauses, three details: {details:?}"
    );
}

#[test]
fn checked_replay_consumes_exactly_the_reread_bytes() {
    let path = log_path("replay-exact-bytes");
    let mut warnings = Vec::new();
    let mut rewriter = Rewrite::after_proof(&path, b"not an event at all\n");
    let prefix = establish_stable_prefix(&path, inputs(), None, &mut warnings, &mut rewriter)
        .expect("the barrier replays the bytes it proved, not the file");
    assert!(
        prefix.bytes().is_empty(),
        "and those bytes are the proven ones"
    );
    assert_eq!(
        fs::read(&path).expect("log"),
        b"not an event at all\n",
        "the file really was rewritten under it"
    );
}

#[test]
fn invalid_terminated_line_refused_not_repaired() {
    let path = log_path("rewritten");
    let corrupt: &[u8] = b"{\"ts\":\"2026-08-20T09:41:02Z\",\"event\":\"not_an_event\"}\n";
    fs::write(&path, corrupt).expect("seed");
    let mut warnings = Vec::new();
    let error = establish_stable_prefix(&path, inputs(), None, &mut warnings, &mut NoEventHooks)
        .expect_err("a committed line that is not an event is corruption");
    assert_eq!(error.step, BarrierStep::CheckedReplay);
    assert!(
        error.detail.contains("line 1"),
        "the refusal names the line: {}",
        error.detail
    );
    assert_eq!(
        fs::read(&path).expect("the log after the refusal"),
        corrupt,
        "the refusal changed the log"
    );
    assert!(
        warnings.is_empty(),
        "and warned about nothing: {warnings:?}"
    );
}

#[test]
fn torn_tail_truncated_on_open_and_recovery_matches_before_append_row() {
    barrier::torn_tail_truncated_on_open_and_recovery_matches_before_append_row();
}

#[test]
fn unsynced_line_recovery_matches_whichever_prefix_survived() {
    barrier::unsynced_line_recovery_matches_whichever_prefix_survived();
}

#[test]
fn synced_line_recovery_matches_after_append_row() {
    barrier::synced_line_recovery_matches_after_append_row();
}

#[test]
fn unsynced_line_made_durable_by_barrier_survives_later_power_loss() {
    barrier::unsynced_line_made_durable_by_barrier_survives_later_power_loss();
}

#[test]
fn unsynced_line_lost_before_barrier_converges_to_before_append_order() {
    let (path, before, before_events) = seeded_prefix("unsynced-lost");
    let after_events = after_append_events(&before_events);

    let unsynced = kill_at("written-complete", SubEffectPoint::Written, &path);
    assert!(unsynced.ends_with(b"\n"), "the line reached the file");
    assert!(unsynced.len() > before.len());

    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .expect("open for truncation")
        .set_len(before.len() as u64)
        .expect("the unsynced tail is lost");

    let mut warnings = Vec::new();
    let log = EventLog::open(EventSite::OpenLog, &path, &mut warnings).expect("open");
    drop(log);
    let survived = fs::read(&path).expect("the log after the open");

    assert_eq!(digest_of(&survived), digest_of(&before));
    assert_eq!(
        TopologyFold::parse_log(&survived).expect("the surviving prefix replays"),
        before_events,
        "a lost line still steered recovery"
    );
    assert!(
        warnings.is_empty(),
        "a lost line is not a torn tail: {warnings:?}"
    );

    let (kept_path, _, kept_before) = seeded_prefix("unsynced-kept");
    let kept = kill_at("written-complete", SubEffectPoint::Written, &kept_path);
    assert!(kept.ends_with(b"\n"));
    let mut warnings = Vec::new();
    let log = EventLog::open(EventSite::OpenLog, &kept_path, &mut warnings).expect("open");
    drop(log);
    assert_eq!(
        TopologyFold::parse_log(&fs::read(&kept_path).expect("log")).expect("replays"),
        after_append_events(&kept_before),
        "without the loss the same fixture must reach the after-append order"
    );
    assert_ne!(before_events, after_events);
}

#[test]
fn unstable_reread_after_open_sync_refuses_resumably() {
    let path = log_path("unstable-resumable");
    let committed = topology_line(3);
    let mut warnings = Vec::new();
    let mut log = EventLog::open(EventSite::OpenLog, &path, &mut warnings).expect("open");
    log.append_topology(EventSite::Append, &committed)
        .expect("a committed prefix");
    drop(log);
    let synced = fs::read(&path).expect("log");
    assert!(!synced.is_empty());

    let mut rewriter = Rewrite::after_sync(&path, b"");
    let error = establish_stable_prefix(&path, inputs(), None, &mut warnings, &mut rewriter)
        .expect_err("an unstable reread authorizes nothing");
    assert_eq!(error.step, BarrierStep::ProvePrefixStable);
    assert!(
        error.to_string().contains("the run is resumable"),
        "the refusal says so in the words the packet uses: {error}"
    );

    assert_eq!(
        fs::read(&path).expect("the log after the refusal"),
        Vec::<u8>::new(),
        "the refusal touched the log"
    );

    let mut prefix =
        establish_stable_prefix(&path, inputs(), None, &mut warnings, &mut NoEventHooks)
            .expect("the next resume establishes the barrier");
    assert!(prefix.bytes().is_empty());
    assert_eq!(prefix.log().opened_at(), EventSite::OpenLog);
    assert_eq!(prefix.log().poisoned_at(), None);

    let untouched = log_path("unstable-resumable-control");
    fs::write(&untouched, &synced).expect("seed");
    let control =
        establish_stable_prefix(&untouched, inputs(), None, &mut warnings, &mut NoEventHooks)
            .expect_err("these lines are refused by the checked fold, not by the proof");
    assert_eq!(
        control.step,
        BarrierStep::CheckedReplay,
        "with the reread stable the proof passes and the barrier reaches the replay"
    );
}

fn typecheck(dir: &Path, name: &str, body: &str) -> (bool, String) {
    let built = crate::effects::tests::crate_under_test();
    let source = dir.join(format!("{name}.rs"));
    fs::write(&source, format!("fn main() {{\n{body}\n}}\n")).expect("the fixture");
    let out = dir.join(format!("{name}-out"));
    fs::create_dir_all(&out).expect("an output directory");
    let output = std::process::Command::new("rustc")
        .args([
            "--edition",
            "2024",
            "--crate-type",
            "bin",
            "--emit=metadata",
        ])
        .arg("--out-dir")
        .arg(&out)
        .args(built.rustc_args())
        .arg(&source)
        .output()
        .expect("rustc runs; it is the compiler that built this test");
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn every_declared_build_refusal_fails_for_the_reason_it_declares() {
    censuses::every_declared_build_refusal_fails_for_the_reason_it_declares();
}

#[test]
fn every_event_site_is_classified_and_the_funnel_accepts_exactly_its_own() {
    sites_and_legacy::every_event_site_is_classified_and_the_funnel_accepts_exactly_its_own();
}

#[test]
fn a_handle_does_not_mix_the_legacy_and_shared_scopes() {
    sites_and_legacy::a_handle_does_not_mix_the_legacy_and_shared_scopes();
}

#[test]
fn an_events_append_site_is_decided_by_the_frozen_transaction_class() {
    sites_and_legacy::an_events_append_site_is_decided_by_the_frozen_transaction_class();
}

#[test]
fn the_grid_varies_shape_and_tail_length_and_tail_content_independently() {
    sites_and_legacy::the_grid_varies_shape_and_tail_length_and_tail_content_independently();
}

#[test]
fn the_legacy_append_stamps_the_clocks_answer_at_every_entry_point() {
    sites_and_legacy::the_legacy_append_stamps_the_clocks_answer_at_every_entry_point();
}

#[test]
fn the_legacy_append_returns_the_event_a_replay_of_this_log_yields() {
    sites_and_legacy::the_legacy_append_returns_the_event_a_replay_of_this_log_yields();
}

#[test]
fn every_kill_point_the_inventory_declares_has_a_case_and_no_case_is_invented() {
    sites_and_legacy::every_kill_point_the_inventory_declares_has_a_case_and_no_case_is_invented();
}

#[test]
fn a_legacy_run_start_at_a_schema_no_run_can_be_read_at_is_refused_and_writes_nothing() {
    sites_and_legacy::a_legacy_run_start_at_a_schema_no_run_can_be_read_at_is_refused_and_writes_nothing();
}

#[test]
fn a_legacy_upgrade_that_leaves_no_readable_run_is_refused_and_writes_nothing() {
    sites_and_legacy::a_legacy_upgrade_that_leaves_no_readable_run_is_refused_and_writes_nothing();
}

#[test]
fn the_older_append_accepts_a_schema_number_exactly_when_a_run_can_be_read_with_it() {
    sites_and_legacy::the_older_append_accepts_a_schema_number_exactly_when_a_run_can_be_read_with_it();
}

#[test]
fn a_topology_line_cannot_carry_a_schema_the_topology_reader_refuses() {
    sites_and_legacy::a_topology_line_cannot_carry_a_schema_the_topology_reader_refuses();
}

#[test]
fn an_append_writes_the_whole_line_once_then_flushes_then_syncs() {
    append_and_poison::an_append_writes_the_whole_line_once_then_flushes_then_syncs();
}

#[test]
fn the_synced_consults_are_offered_after_the_data_is_durable() {
    append_and_poison::the_synced_consults_are_offered_after_the_data_is_durable();
}

#[test]
fn open_syncs_the_surviving_prefix_and_the_ledger_agrees_with_the_filesystem() {
    append_and_poison::open_syncs_the_surviving_prefix_and_the_ledger_agrees_with_the_filesystem();
}

#[test]
fn every_error_return_case_leaves_its_tabled_shape_names_its_point_and_poisons_the_handle() {
    append_and_poison::every_error_return_case_leaves_its_tabled_shape_names_its_point_and_poisons_the_handle();
}

#[test]
fn a_handle_poisoned_at_one_site_names_that_site_when_refused_at_another() {
    append_and_poison::a_handle_poisoned_at_one_site_names_that_site_when_refused_at_another();
}

#[test]
fn a_value_the_wire_cannot_carry_does_not_enter_the_append_and_does_not_poison() {
    append_and_poison::a_value_the_wire_cannot_carry_does_not_enter_the_append_and_does_not_poison(
    );
}

#[test]
fn reopening_through_openlog_is_what_clears_a_poisoning() {
    append_and_poison::reopening_through_openlog_is_what_clears_a_poisoning();
}

#[test]
fn every_append_point_is_offered_in_every_mode_the_frozen_inventory_declares() {
    append_and_poison::every_append_point_is_offered_in_every_mode_the_frozen_inventory_declares();
}

#[test]
fn the_written_kill_shape_moves_where_a_kill_lands_and_not_what_is_durable() {
    append_and_poison::the_written_kill_shape_moves_where_a_kill_lands_and_not_what_is_durable();
}

#[test]
fn a_fresh_log_establishes_the_barrier_trivially_and_hands_out_a_handle() {
    barrier::a_fresh_log_establishes_the_barrier_trivially_and_hands_out_a_handle();
}

#[test]
fn the_barrier_syncs_before_it_rereads_and_proves_before_it_replays() {
    barrier::the_barrier_syncs_before_it_rereads_and_proves_before_it_replays();
}

#[test]
fn the_parsed_events_really_reach_the_checked_fold() {
    barrier::the_parsed_events_really_reach_the_checked_fold();
}

#[test]
fn a_first_line_digest_that_disagrees_with_the_commit_record_refuses() {
    barrier::a_first_line_digest_that_disagrees_with_the_commit_record_refuses();
}

#[test]
fn every_barrier_step_is_reachable_and_named() {
    barrier::every_barrier_step_is_reachable_and_named();
}

#[test]
fn the_event_log_is_written_in_exactly_one_module() {
    censuses::the_event_log_is_written_in_exactly_one_module();
}

#[test]
fn the_stable_prefix_barrier_is_the_only_way_a_log_becomes_a_topology_fold() {
    censuses::the_stable_prefix_barrier_is_the_only_way_a_log_becomes_a_topology_fold();
}

#[test]
fn the_blanking_this_census_depends_on_is_live() {
    censuses::the_blanking_this_census_depends_on_is_live();
}

#[test]
fn the_legacy_engine_reports_and_stops_on_a_returned_append_error() {
    censuses::the_legacy_engine_reports_and_stops_on_a_returned_append_error();
}
