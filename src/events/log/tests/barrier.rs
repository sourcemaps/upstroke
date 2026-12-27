#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeSet;
use std::fs;

use sha2::{Digest, Sha256};

use super::super::*;
use super::fixtures::{
    Witness, after_append_events, assert_replays_twice_to, digest_of, inputs, log_path,
    replayable_prefix, scratch, seeded_prefix, topology_line,
};
use super::kill_at;
use crate::util::DurableStep;
pub(super) fn a_fresh_log_establishes_the_barrier_trivially_and_hands_out_a_handle() {
    let path = log_path("barrier-fresh");
    let mut warnings = Vec::new();
    let mut witness = Witness::default();
    let mut prefix = establish_stable_prefix(&path, inputs(), None, &mut warnings, &mut witness)
        .expect("a fresh log establishes the barrier");

    assert!(prefix.bytes().is_empty(), "no prefix");
    assert!(prefix.fold().started().is_none(), "and nothing folded");
    assert_eq!(
        witness.file_syncs().len(),
        1,
        "the empty prefix is still synced"
    );
    prefix
        .log()
        .append_topology(EventSite::Append, &topology_line(1))
        .expect("the handle the barrier entitles this command to");
}
pub(super) fn the_barrier_syncs_before_it_rereads_and_proves_before_it_replays() {
    let path = log_path("barrier-order");
    let mut warnings = Vec::new();
    let mut witness = Witness::default();
    establish_stable_prefix(&path, inputs(), None, &mut warnings, &mut witness)
        .expect("barrier holds");

    let phases: Vec<String> = witness
        .phases
        .iter()
        .map(|(site, phase)| format!("{}/{phase}", site.name()))
        .collect();
    assert_eq!(
        phases,
        vec![
            "OpenLog/before",
            "OpenLog/after",
            "ProvePrefixStable/before",
            "ProvePrefixStable/after",
        ],
        "the barrier's steps in the order stable_prefix_barrier states them"
    );
    assert_eq!(witness.ledger.len(), 2);
}
pub(super) fn the_parsed_events_really_reach_the_checked_fold() {
    let path = log_path("replay-reached");
    let mut warnings = Vec::new();
    let mut log = EventLog::open(EventSite::OpenLog, &path, &mut warnings).expect("open");
    log.append_topology(EventSite::Append, &topology_line(1))
        .expect("a defer_wait_elapsed is a well-formed line");
    drop(log);

    let error = establish_stable_prefix(&path, inputs(), None, &mut warnings, &mut NoEventHooks)
        .expect_err("a topology log that does not start with run_started is refused");
    assert_eq!(error.step, BarrierStep::CheckedReplay);
    assert!(
        error.detail.contains("before this log's `run_started`"),
        "the fold's own refusal, not the parser's: {}",
        error.detail
    );
}
pub(super) fn a_first_line_digest_that_disagrees_with_the_commit_record_refuses() {
    let path = log_path("first-line-digest");
    let mut warnings = Vec::new();
    let mut log = EventLog::open(EventSite::OpenLog, &path, &mut warnings).expect("open");
    log.append_topology(EventSite::Append, &topology_line(1))
        .expect("append");
    drop(log);

    let bytes = fs::read(&path).expect("log");
    let actual = first_line_digest(&bytes).expect("a committed first line");
    let expected = {
        let end = bytes
            .iter()
            .position(|byte| *byte == b'\n')
            .expect("newline");
        format!("sha256:{:x}", Sha256::digest(&bytes[..end]))
    };
    assert_eq!(
        actual, expected,
        "the digest is over the line without its newline"
    );

    let disagreeing = "sha256:0000000000000000000000000000000000000000000000000000000000000000";
    let error = establish_stable_prefix(
        &path,
        inputs(),
        Some(disagreeing),
        &mut warnings,
        &mut NoEventHooks,
    )
    .expect_err("a first line the commit record does not recognise refuses");
    assert_eq!(error.step, BarrierStep::ProvePrefixStable);
    assert!(error.detail.contains(disagreeing), "{}", error.detail);

    let empty = log_path("first-line-digest-empty");
    let error = establish_stable_prefix(
        &empty,
        inputs(),
        Some(disagreeing),
        &mut warnings,
        &mut NoEventHooks,
    )
    .expect_err("a commit record without its committed line refuses");
    assert_eq!(error.step, BarrierStep::ProvePrefixStable);
    assert!(
        error.detail.contains("no committed first line"),
        "{}",
        error.detail
    );
    assert!(!empty.exists() && warnings.is_empty(), "{warnings:?}");
}
pub(super) fn every_barrier_step_is_reachable_and_named() {
    assert_eq!(BarrierStep::ALL.len(), 4);
    let names: BTreeSet<&str> = BarrierStep::ALL.iter().map(|step| step.name()).collect();
    assert_eq!(names.len(), 4, "four distinct names");
    for step in BarrierStep::ALL {
        assert!(
            step.name().starts_with("Event.") || step.name() == "the checked replay",
            "a step's name has to be something the registry can be keyed by: {step}"
        );
    }

    let tree = scratch("barrier-open-fails");
    let missing = tree.path().join("no-such-directory").join("events.jsonl");
    let mut warnings = Vec::new();
    let error = establish_stable_prefix(&missing, inputs(), None, &mut warnings, &mut NoEventHooks)
        .expect_err("an unopenable log refuses at the open");
    assert_eq!(error.step, BarrierStep::OpenLog);
}

pub(super) fn torn_tail_truncated_on_open_and_recovery_matches_before_append_row() {
    let (path, before, before_events) = seeded_prefix("torn-before-append-row");

    let killed = kill_at("written-torn", SubEffectPoint::Written, &path);
    assert!(
        killed.len() > before.len(),
        "the child died before it wrote anything, so there is no torn tail to truncate"
    );
    assert!(
        !killed.ends_with(b"\n"),
        "a torn tail has no commit marker: {}",
        String::from_utf8_lossy(&killed[before.len()..])
    );

    let mut warnings = Vec::new();
    let log = EventLog::open(EventSite::OpenLog, &path, &mut warnings).expect("open");
    drop(log);

    let survived = fs::read(&path).expect("the log after the open");
    assert_eq!(
        digest_of(&survived),
        digest_of(&before),
        "the surviving prefix is not the before-append one"
    );
    assert_eq!(
        TopologyFold::parse_log(&survived).expect("the surviving prefix replays"),
        before_events,
        "recovery would follow the after-append order for a line that was never committed"
    );
    assert!(
        warnings
            .iter()
            .any(|warning| warning.contains("never finished being written")),
        "the truncation is reported: {warnings:?}"
    );
    assert_ne!(before_events, after_append_events(&before_events));
}

pub(super) fn unsynced_line_recovery_matches_whichever_prefix_survived() {
    let (path, _before, before_events) = seeded_prefix("unsynced-whichever");
    let after_events = after_append_events(&before_events);
    assert_ne!(before_events, after_events, "the two rows must differ");

    let killed = kill_at("written-complete", SubEffectPoint::Written, &path);
    assert!(
        killed.ends_with(b"\n"),
        "the complete-unsynced shape is the whole line, commit marker included"
    );

    let mut warnings = Vec::new();
    let log = EventLog::open(EventSite::OpenLog, &path, &mut warnings).expect("open");
    drop(log);
    let survived = fs::read(&path).expect("the log after the open");
    let recovered = TopologyFold::parse_log(&survived).expect("the surviving prefix replays");

    assert!(
        recovered == before_events || recovered == after_events,
        "recovery followed neither row: {recovered:?}"
    );
    assert_eq!(
        recovered, after_events,
        "on this machine the line survived the kill, so recovery follows the after-append order"
    );
    assert!(
        warnings.is_empty(),
        "a complete line is not a torn tail and nothing was truncated: {warnings:?}"
    );
    assert_eq!(
        digest_of(&survived),
        digest_of(&killed),
        "the open changed a prefix that was already at a commit marker"
    );
}

pub(super) fn synced_line_recovery_matches_after_append_row() {
    let (path, before, before_events) = seeded_prefix("synced-after-append-row");
    let after_events = after_append_events(&before_events);

    let killed = kill_at("synced", SubEffectPoint::Synced, &path);
    assert!(killed.ends_with(b"\n"));
    assert!(killed.len() > before.len());

    let mut warnings = Vec::new();
    let log = EventLog::open(EventSite::OpenLog, &path, &mut warnings).expect("open");
    drop(log);
    let survived = fs::read(&path).expect("the log after the open");

    assert_eq!(
        TopologyFold::parse_log(&survived).expect("the surviving prefix replays"),
        after_events,
        "a synced line is not 'either prefix'"
    );
    assert_ne!(
        TopologyFold::parse_log(&survived).expect("replays"),
        before_events,
        "recovery followed the before-append row for a line that was made durable"
    );
    assert!(warnings.is_empty(), "{warnings:?}");

    let (replayable, seeded) = replayable_prefix("synced-after-append-row-replayable");
    let killed = kill_at("synced", SubEffectPoint::Synced, &replayable);
    assert!(killed.ends_with(b"\n") && killed.len() > seeded.len());
    let mut warnings = Vec::new();
    let recovered = establish_stable_prefix(
        &replayable,
        inputs(),
        None,
        &mut warnings,
        &mut NoEventHooks,
    )
    .expect("the next open proves the run's prefix with the synced line in it");
    assert_eq!(
        recovered.events(),
        &after_append_events(&TopologyFold::parse_log(&seeded).expect("the seed parses"))[..],
        "a synced line is part of the run's surviving prefix"
    );
    assert_replays_twice_to(&replayable, recovered.fold());
}

pub(super) fn unsynced_line_made_durable_by_barrier_survives_later_power_loss() {
    let (path, _before, before_events) = seeded_prefix("barrier-durability");
    let after_events = after_append_events(&before_events);

    let unsynced = kill_at("written-complete", SubEffectPoint::Written, &path);
    assert!(unsynced.ends_with(b"\n"));
    let full = unsynced.len() as u64;

    let mut witness = Witness::default().recording_durability();
    let mut warnings = Vec::new();
    let log = EventLog::open_hooked(EventSite::OpenLog, &path, &mut warnings, &mut witness)
        .expect("open");
    drop(log);
    assert_eq!(
        witness.file_syncs(),
        vec![full],
        "the open synced the surviving prefix at its full length"
    );
    assert!(witness.steps().contains(&DurableStep::SyncedFile));

    let torn = kill_at("written-torn", SubEffectPoint::Written, &path);
    assert!(
        !torn.ends_with(b"\n"),
        "the second crash left no commit marker"
    );
    assert!(torn.len() > unsynced.len());

    let mut warnings = Vec::new();
    let log = EventLog::open(EventSite::OpenLog, &path, &mut warnings).expect("open");
    drop(log);
    let survived = fs::read(&path).expect("the log after the second open");

    assert_eq!(
        digest_of(&survived),
        digest_of(&unsynced),
        "the barrier-synced prefix did not survive the second crash"
    );
    assert_eq!(
        TopologyFold::parse_log(&survived).expect("the surviving prefix replays"),
        after_events,
        "the line the barrier made durable was reverted by a later loss"
    );
    assert_ne!(before_events, after_events);
}
