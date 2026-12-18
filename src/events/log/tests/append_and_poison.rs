#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeSet;
use std::fs;

use super::super::*;
use super::fixtures::{FailAt, Witness, append_site_lines, commit, log_path, topology_line};
use crate::events::{BudgetExceeded, BudgetKind, EventBody};
use crate::util::DurableStep;
fn event_log_message(error: &UpstrokeError) -> &str {
    match error {
        UpstrokeError::EventLog { message, .. } => message,
        other => panic!("not an event-log error: {other}"),
    }
}
fn unserializable() -> EventBody {
    EventBody::BudgetExceeded {
        data: BudgetExceeded {
            budget: BudgetKind::Run,
            limit_usd: f64::NAN,
            spent_usd: 1.0,
            task: "t1".to_owned(),
        },
    }
}
#[derive(Debug, Default)]
struct TornWriter;
impl EventHooks for TornWriter {
    fn written_kill_shape(&mut self, _site: EventSite) -> WrittenShape {
        WrittenShape::Torn
    }
}
const ERROR_RETURN_CASES: &[(SubEffectPoint, bool)] = &[
    (SubEffectPoint::Written, false),
    (SubEffectPoint::WrittenFull, true),
    (SubEffectPoint::Synced, true),
];
pub(super) fn an_append_writes_the_whole_line_once_then_flushes_then_syncs() {
    let path = log_path("append-trace");
    let mut warnings = Vec::new();
    let mut witness = Witness::default().recording_durability();
    let mut log = EventLog::open_hooked(EventSite::OpenLog, &path, &mut warnings, &mut witness)
        .expect("open");
    let before = witness.durability.records().len();

    log.append_topology_hooked(EventSite::Append, &topology_line(1), &mut witness)
        .expect("append");

    let all = witness.durability.records();
    let appended: Vec<_> = all[before..].to_vec();
    assert_eq!(
        appended
            .iter()
            .map(|record| record.step)
            .collect::<Vec<_>>(),
        vec![
            DurableStep::Wrote,
            DurableStep::Flushed,
            DurableStep::SyncedData
        ],
        "the append's exact primitive sequence: {appended:?}"
    );
    let on_disk = fs::read(&path).expect("log");
    assert_eq!(
        appended[0].len,
        on_disk.len() as u64,
        "the one write carried the whole line, its LF commit marker included"
    );
    assert_eq!(
        on_disk.last(),
        Some(&b'\n'),
        "and the line the count is measured against really is complete"
    );
    assert_eq!(
        appended[2].len,
        on_disk.len() as u64,
        "and the sync made all of it durable"
    );
}
pub(super) fn the_synced_consults_are_offered_after_the_data_is_durable() {
    let path = log_path("synced-coordinate");
    let mut warnings = Vec::new();
    let mut witness = Witness::default().recording_durability();
    let mut log = EventLog::open_hooked(EventSite::OpenLog, &path, &mut warnings, &mut witness)
        .expect("open");
    witness.at_consult.clear();
    witness.durability.clear();
    log.append_topology_hooked(EventSite::Append, &topology_line(1), &mut witness)
        .expect("append");

    for mode in InjectionMode::ALL {
        let (_, _, at) = witness
            .at_consult
            .iter()
            .find(|(point, offered, _)| *point == SubEffectPoint::Synced && offered == mode)
            .unwrap_or_else(|| panic!("Synced/{mode:?} was never offered at all"));
        assert!(
            at.contains(&DurableStep::SyncedData),
            "Synced/{mode:?} was offered before the append's own sync_data ran, so a fault \
             injected there stands in place of the sync rather than following it: {at:?}"
        );
        assert_eq!(
            at.last(),
            Some(&DurableStep::SyncedData),
            "Synced/{mode:?} is offered immediately after the sync and not later: {at:?}"
        );
    }

    let written = witness
        .at_consult
        .iter()
        .find(|(point, mode, _)| {
            *point == SubEffectPoint::Written && *mode == InjectionMode::ErrorReturn
        })
        .map(|(_, _, at)| at.clone())
        .expect("Written/ErrorReturn is offered");
    assert!(
        written.is_empty(),
        "the partial-write coordinate is offered before anything is written: {written:?}"
    );
}
pub(super) fn open_syncs_the_surviving_prefix_and_the_ledger_agrees_with_the_filesystem() {
    let path = log_path("sync-prefix");

    let mut warnings = Vec::new();
    let mut first = EventLog::open(EventSite::OpenLog, &path, &mut warnings).expect("create");
    let mut unsynced = FailAt::error(SubEffectPoint::WrittenFull);
    first
        .append_topology_hooked(EventSite::Append, &topology_line(1), &mut unsynced)
        .expect_err("the append returns at WrittenFull");
    drop(first);

    let on_disk = fs::read(&path).expect("log");
    assert!(!on_disk.is_empty(), "the unsynced line is in the file");
    assert_eq!(on_disk.last(), Some(&b'\n'), "and it is complete");

    let mut witness = Witness::default();
    let mut warnings = Vec::new();
    let _log = EventLog::open_hooked(EventSite::OpenLog, &path, &mut warnings, &mut witness)
        .expect("reopen");

    let length = fs::metadata(&path).expect("metadata").len();
    assert_eq!(
        witness.file_syncs(),
        vec![length],
        "one file sync, of the whole surviving prefix; the filesystem says {length}"
    );
    assert_eq!(
        length,
        on_disk.len() as u64,
        "and nothing was truncated: the line was complete"
    );
}
pub(super) fn every_error_return_case_leaves_its_tabled_shape_names_its_point_and_poisons_the_handle()
 {
    assert_eq!(
        ERROR_RETURN_CASES.len(),
        3,
        "three cases, and `fault_injection_registry.structure` names three"
    );
    assert_eq!(
        ERROR_RETURN_CASES
            .iter()
            .map(|(_, complete)| *complete)
            .collect::<BTreeSet<_>>()
            .len(),
        2
    );

    let mut sites: Vec<(EventSite, Option<TopologyLine>)> = append_site_lines()
        .into_iter()
        .map(|(site, line)| (site, Some(line)))
        .collect();
    sites.push((EventSite::LegacyAppend, None));
    assert_eq!(
        sites.len(),
        4,
        "three schema-4 append sites and the legacy one"
    );

    for (case, (point, leaves_complete_line)) in ERROR_RETURN_CASES.iter().enumerate() {
        for (index, (site, line)) in sites.iter().enumerate() {
            let site = *site;
            let path = log_path(&format!("err-{case}-{index}"));
            let open_site = if site == EventSite::LegacyAppend {
                EventSite::LegacyOpenLog
            } else {
                EventSite::OpenLog
            };
            let mut warnings = Vec::new();
            let mut log = EventLog::open(open_site, &path, &mut warnings).expect("open");

            let mut failing = FailAt::error(*point);
            let error = match line {
                None => log
                    .append_hooked(site, commit("a", "first"), &mut failing)
                    .expect_err("the append returns Err"),
                Some(line) => log
                    .append_topology_hooked(site, line, &mut failing)
                    .expect_err("the append returns Err"),
            };

            let quoted = |point: &SubEffectPoint| format!("`{}`", point.name());
            assert!(
                event_log_message(&error).contains(&quoted(point)),
                "`{}` must name its point: {error}",
                point.name()
            );
            for other in ERROR_RETURN_CASES.iter().map(|(other, _)| other) {
                assert_eq!(
                    event_log_message(&error).contains(&quoted(other)),
                    other == point,
                    "the message names exactly the injected point and no other: {error}"
                );
            }
            assert_eq!(
                log.poisoned_at(),
                Some(*point),
                "`{}` must poison the handle at its own point",
                point.name()
            );
            assert_eq!(
                log.poisoned_site(),
                Some(site),
                "and at the site the append was made at"
            );

            let durable = fs::read(&path).expect("log");
            assert!(!durable.is_empty(), "something was written");
            assert_eq!(
                durable.last() == Some(&b'\n'),
                *leaves_complete_line,
                "`{}` left the wrong durable shape: {:?}",
                point.name(),
                String::from_utf8_lossy(&durable)
            );

            for attempt in 1..=3 {
                let later = match line {
                    None => log
                        .append(site, commit("b", "second"))
                        .expect_err("a poisoned handle refuses"),
                    Some(line) => log
                        .append_topology(site, line)
                        .expect_err("a poisoned handle refuses"),
                };
                assert!(
                    event_log_message(&later).contains(POISONED_PREFIX)
                        && event_log_message(&later).contains(&quoted(point)),
                    "attempt {attempt}: the refusal names the poisoning point: {later}"
                );
                assert!(
                    event_log_message(&later).contains(&format!("`Event.{}`", site.name())),
                    "attempt {attempt}: and the site it was poisoned at: {later}"
                );
                assert_eq!(
                    log.poisoned_at(),
                    Some(*point),
                    "attempt {attempt}: the poison is still there afterwards"
                );
                assert_eq!(
                    fs::read(&path).expect("log"),
                    durable,
                    "attempt {attempt}: and appended nothing"
                );
            }
        }
    }
}
pub(super) fn a_handle_poisoned_at_one_site_names_that_site_when_refused_at_another() {
    let lines = append_site_lines();
    assert!(
        lines.len() >= 2,
        "this test needs two distinct append sites on one handle"
    );

    for (poison_at, poison_line) in &lines {
        for (attempt_at, attempt_line) in &lines {
            if poison_at == attempt_at {
                continue;
            }
            let path = log_path(&format!(
                "crossed-{}-{}",
                poison_at.name(),
                attempt_at.name()
            ));
            let mut warnings = Vec::new();
            let mut log = EventLog::open(EventSite::OpenLog, &path, &mut warnings).expect("open");

            let mut failing = FailAt::error(SubEffectPoint::Written);
            log.append_topology_hooked(*poison_at, poison_line, &mut failing)
                .expect_err("the append returns Err");
            assert_eq!(
                log.poisoned_site(),
                Some(*poison_at),
                "the handle records the site it was poisoned at"
            );

            let refused = log
                .append_topology(*attempt_at, attempt_line)
                .expect_err("a poisoned handle refuses");
            let message = event_log_message(&refused);
            assert!(
                message.contains(&format!("`Event.{}`", poison_at.name())),
                "the refusal must name the site the handle was POISONED at \
                 (`Event.{}`), not the one now being attempted: {refused}",
                poison_at.name()
            );
            assert!(
                !message.contains(&format!("`Event.{}`", attempt_at.name())),
                "…and must not name `Event.{}`, which is where the outcome did NOT \
                 become unknown: {refused}",
                attempt_at.name()
            );
            assert!(
                message.contains("`Written`"),
                "the point half is held constant here and must still be named: {refused}"
            );
        }
    }
}
pub(super) fn a_value_the_wire_cannot_carry_does_not_enter_the_append_and_does_not_poison() {
    let path = log_path("unserializable");
    let mut warnings = Vec::new();
    let mut log = EventLog::open(EventSite::LegacyOpenLog, &path, &mut warnings).expect("open");

    let refused = log
        .append(EventSite::LegacyAppend, unserializable())
        .expect_err("a NaN does not survive JSON");
    assert!(
        refused
            .to_string()
            .contains("budget_exceeded does not survive its own wire format"),
        "{refused}"
    );
    assert_eq!(
        fs::read(&path).expect("log").len(),
        0,
        "nothing was written"
    );
    assert_eq!(log.poisoned_at(), None, "and the handle is still usable");

    log.append(EventSite::LegacyAppend, commit("a", "m"))
        .expect("the next append still works");
    assert!(fs::read(&path).expect("log").ends_with(b"\n"));
}
pub(super) fn reopening_through_openlog_is_what_clears_a_poisoning() {
    let path = log_path("reopen-clears");
    let mut warnings = Vec::new();
    let mut log = EventLog::open(EventSite::OpenLog, &path, &mut warnings).expect("open");
    let mut failing = FailAt::error(SubEffectPoint::Synced);
    log.append_topology_hooked(EventSite::Append, &topology_line(1), &mut failing)
        .expect_err("Err at Synced");
    assert_eq!(log.poisoned_at(), Some(SubEffectPoint::Synced));
    drop(log);

    let mut reopened = EventLog::open(EventSite::OpenLog, &path, &mut warnings).expect("reopen");
    assert_eq!(reopened.poisoned_at(), None, "the reopen is the clearing");
    reopened
        .append_topology(EventSite::Append, &topology_line(2))
        .expect("and the handle works");
    assert_eq!(
        fs::read(&path)
            .expect("log")
            .iter()
            .filter(|b| **b == b'\n')
            .count(),
        2,
        "the errored line was durable and the new one is beside it"
    );
}
pub(super) fn every_append_point_is_offered_in_every_mode_the_frozen_inventory_declares() {
    let points = EventSite::Append.sub_effects();
    assert_eq!(
        points,
        &[
            SubEffectPoint::Written,
            SubEffectPoint::WrittenFull,
            SubEffectPoint::Synced
        ],
        "the frozen inventory's three append points, in its order"
    );

    for (site, line) in append_site_lines() {
        assert_eq!(
            site.sub_effects(),
            points,
            "`{}` declares different points from `Event.Append`",
            site.name()
        );
        let path = log_path(&format!("append-offers-{}", site.name()));
        let mut warnings = Vec::new();
        let mut log = EventLog::open(EventSite::OpenLog, &path, &mut warnings).expect("open");
        let mut witness = Witness::default();
        log.append_topology_hooked(site, &line, &mut witness)
            .expect("append");

        for point in points {
            for mode in point.modes() {
                assert!(
                    witness.offered_at(*point, *mode),
                    "`Event.{}` never offered `{point}` in {mode:?} mode",
                    site.name()
                );
            }
        }
        assert!(
            witness
                .offered
                .iter()
                .all(|(offered_site, _, _)| *offered_site == site),
            "`Event.{}` offered a coordinate under another site's name: {:?}",
            site.name(),
            witness.offered
        );
        assert_eq!(
            witness.offered.len(),
            5,
            "`Event.{}` offered something else: {:?}",
            site.name(),
            witness.offered
        );
        assert!(
            !witness.offered_at(SubEffectPoint::WrittenFull, InjectionMode::Kill),
            "`WrittenFull` declares no kill mode; offering one would manufacture a \
             coverage obligation the design does not make"
        );
        assert_eq!(
            witness
                .phases
                .iter()
                .filter(|(phase_site, _)| *phase_site == site)
                .count(),
            2,
            "`Event.{}`: both hook phases",
            site.name()
        );
        assert!(
            fs::read(&path).expect("log").ends_with(b"\n"),
            "`Event.{}` committed its line",
            site.name()
        );
    }
}
pub(super) fn the_written_kill_shape_moves_where_a_kill_lands_and_not_what_is_durable() {
    let mut bytes = Vec::new();
    for (tag, shape) in [("complete", false), ("torn", true)] {
        let path = log_path(&format!("kill-shape-{tag}"));
        let mut warnings = Vec::new();
        let mut log = EventLog::open(EventSite::OpenLog, &path, &mut warnings).expect("open");
        if shape {
            log.append_topology_hooked(EventSite::Append, &topology_line(7), &mut TornWriter)
                .expect("append");
        } else {
            log.append_topology(EventSite::Append, &topology_line(7))
                .expect("append");
        }
        bytes.push(fs::read(&path).expect("log"));
    }
    assert_eq!(bytes[0], bytes[1], "the durable result is the same");
    assert_eq!(bytes[0].last(), Some(&b'\n'));
    assert_eq!(
        NoEventHooks.written_kill_shape(EventSite::Append),
        WrittenShape::Complete,
        "production asks for one write_all, which is what the pre-move writer did"
    );
}
