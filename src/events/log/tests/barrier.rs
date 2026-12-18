#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeSet;
use std::fs;

use sha2::{Digest, Sha256};

use super::super::*;
use super::fixtures::{Witness, inputs, log_path, scratch, topology_line};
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
