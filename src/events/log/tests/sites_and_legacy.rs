#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeSet;
use std::fs;

use super::super::*;
use super::KILL_CASES;
use super::fixtures::{
    LOSSY_AS_READ_BACK, LOSSY_CONSTRUCTED, append_site_lines, appended_timestamps, commit,
    duration_of, log_path, lossy_duration_attempt, open_grid, scratch, topology_line,
};
const SITE_ROLES: &[(EventSite, &str)] = &[
    (EventSite::OpenLog, "open"),
    (EventSite::LegacyOpenLog, "open"),
    (EventSite::AppendFirst, "schema-4 append"),
    (EventSite::Append, "schema-4 append"),
    (EventSite::AppendInformational, "schema-4 append"),
    (EventSite::LegacyAppend, "schema-1..3 append"),
    (
        EventSite::ProvePrefixStable,
        "read-only barrier observation",
    ),
];
pub(super) fn every_event_site_is_classified_and_the_funnel_accepts_exactly_its_own() {
    let classified: BTreeSet<EventSite> = SITE_ROLES.iter().map(|(site, _)| *site).collect();
    let declared: BTreeSet<EventSite> = EventSite::ALL.iter().copied().collect();
    assert_eq!(
        classified, declared,
        "every site the frozen inventory declares needs a role in this table"
    );
    assert_eq!(
        SITE_ROLES
            .iter()
            .map(|(_, role)| *role)
            .collect::<BTreeSet<_>>()
            .len(),
        4,
        "four roles, and a site that acquired a fifth has to be argued about"
    );

    let tree = scratch("partition");
    let dir = tree.path();
    for (site, role) in SITE_ROLES {
        let path = dir.join(format!("{}.jsonl", site.name()));
        let mut warnings = Vec::new();
        let opened = EventLog::open(*site, &path, &mut warnings);
        assert_eq!(
            opened.is_ok(),
            *role == "open",
            "`Event.{}` opening: role is {role}",
            site.name()
        );
        if let Err(error) = opened {
            assert!(
                error.to_string().contains("is not an open site"),
                "the refusal has to say why: {error}"
            );
            continue;
        }
    }

    let lines = append_site_lines();
    let legacy_path = dir.join("legacy-appends.jsonl");
    let shared_path = dir.join("shared-appends.jsonl");
    for (site, role) in SITE_ROLES {
        let mut warnings = Vec::new();
        let mut legacy = EventLog::open(EventSite::LegacyOpenLog, &legacy_path, &mut warnings)
            .expect("a legacy handle");
        let mut shared = EventLog::open(EventSite::OpenLog, &shared_path, &mut warnings)
            .expect("a shared handle");
        assert_eq!(
            legacy.append(*site, commit("a", "m")).is_ok(),
            *role == "schema-1..3 append",
            "`Event.{}` through the legacy append",
            site.name()
        );
        let line = lines
            .iter()
            .find(|(candidate, _)| candidate == site)
            .map_or_else(|| topology_line(1), |(_, line)| line.clone());
        assert_eq!(
            shared.append_topology(*site, &line).is_ok(),
            *role == "schema-4 append",
            "`Event.{}` through the schema-4 append",
            site.name()
        );
    }
}
pub(super) fn a_handle_does_not_mix_the_legacy_and_shared_scopes() {
    let path = log_path("scopes");
    let mut warnings = Vec::new();

    let mut legacy =
        EventLog::open(EventSite::LegacyOpenLog, &path, &mut warnings).expect("a legacy handle");
    let refused = legacy
        .append_topology(EventSite::Append, &topology_line(1))
        .expect_err("a schema-3 log does not take schema-4 lines");
    assert!(refused.to_string().contains("does not accept"), "{refused}");

    let shared_path = log_path("scopes-shared");
    let mut shared =
        EventLog::open(EventSite::OpenLog, &shared_path, &mut warnings).expect("a shared handle");
    let refused = shared
        .append(EventSite::LegacyAppend, commit("a", "m"))
        .expect_err("a schema-4 log does not take legacy events");
    assert!(refused.to_string().contains("does not accept"), "{refused}");

    assert_eq!(fs::read(&path).expect("legacy log").len(), 0);
    assert_eq!(fs::read(&shared_path).expect("shared log").len(), 0);
    assert_eq!(legacy.poisoned_at(), None, "a refusal is not a poisoning");
    assert_eq!(shared.poisoned_at(), None);
}
const INFORMATIONAL_KINDS: &[&str] = &["capacity_snapshot", "pool_exhausted", "design_defect"];
pub(super) fn an_events_append_site_is_decided_by_the_frozen_transaction_class() {
    let expected: &[(&str, EventSite)] = &[
        ("run_started", EventSite::AppendFirst),
        ("capacity_snapshot", EventSite::AppendInformational),
        ("pool_exhausted", EventSite::AppendInformational),
        ("design_defect", EventSite::AppendInformational),
        ("defer_wait_elapsed", EventSite::Append),
        ("task_merged", EventSite::Append),
        ("run_finished", EventSite::Append),
    ];
    for (kind, site) in expected {
        let derived = if *kind == "run_started" {
            EventSite::AppendFirst
        } else if INFORMATIONAL_KINDS.contains(kind) {
            EventSite::AppendInformational
        } else {
            EventSite::Append
        };
        assert_eq!(
            derived, *site,
            "the table disagrees with itself about {kind}"
        );
    }

    let line = topology_line(4);
    assert_eq!(line.kind(), "defer_wait_elapsed");
    assert_eq!(line.site(), EventSite::Append);

    let classified: Vec<(&str, EventSite)> = append_site_lines()
        .iter()
        .map(|(_, line)| (line.kind(), line.site()))
        .collect();
    for (kind, site) in &classified {
        let from_table = expected
            .iter()
            .find(|(candidate, _)| candidate == kind)
            .map(|(_, site)| *site)
            .unwrap_or_else(|| panic!("{kind} is not in the transcribed table"));
        assert_eq!(*site, from_table, "{kind} was filed at the wrong site");
    }
    assert_eq!(
        classified
            .iter()
            .map(|(_, site)| *site)
            .collect::<BTreeSet<_>>()
            .len(),
        3,
        "three kinds, three distinct sites: {classified:?}"
    );

    let path = log_path("site-for-kind");
    let mut warnings = Vec::new();
    let mut log = EventLog::open(EventSite::OpenLog, &path, &mut warnings).expect("open");
    let refused = log
        .append_topology(EventSite::AppendInformational, &line)
        .expect_err("a transaction event does not belong at the lenient site");
    assert!(
        refused.to_string().contains("belongs at `Event.Append`"),
        "the refusal names where it does belong: {refused}"
    );
    assert_eq!(fs::read(&path).expect("log").len(), 0);
}
pub(super) fn the_grid_varies_shape_and_tail_length_and_tail_content_independently() {
    let grid = open_grid();
    assert_eq!(grid.len(), 13, "thirteen shapes");
    let tails: BTreeSet<usize> = grid
        .iter()
        .filter_map(|(_, bytes)| bytes.as_ref())
        .map(|bytes| {
            let keep = bytes
                .iter()
                .rposition(|byte| *byte == b'\n')
                .map_or(0, |index| index + 1);
            bytes.len() - keep
        })
        .collect();
    assert_eq!(
        tails.len(),
        6,
        "six distinct torn-tail lengths (0, 1, 5, 11, 12, 53): {tails:?}"
    );
    let committed: BTreeSet<usize> = grid
        .iter()
        .filter_map(|(_, bytes)| bytes.as_ref())
        .map(|bytes| bytes.iter().filter(|byte| **byte == b'\n').count())
        .collect();
    assert!(
        committed.len() >= 4,
        "at least four distinct committed-line counts: {committed:?}"
    );
    assert_eq!(
        grid.iter().filter(|(_, bytes)| bytes.is_none()).count(),
        1,
        "exactly one absent-file cell"
    );
}
pub(super) fn the_legacy_append_stamps_the_clocks_answer_at_every_entry_point() {
    let path = log_path("ts-value");
    let mut warnings = Vec::new();
    let mut log =
        EventLog::open(EventSite::LegacyOpenLog, &path, &mut warnings).expect("open the log");

    let before = crate::util::rfc3339_utc_now();
    let plain = log
        .append(EventSite::LegacyAppend, commit("0f5c1c4", "plain"))
        .expect("append");
    let hooked = log
        .append_hooked(
            EventSite::LegacyAppend,
            commit("deadbee", "hooked"),
            &mut NoEventHooks,
        )
        .expect("append_hooked");
    let after = crate::util::rfc3339_utc_now();

    assert_ne!(
        before, "1970-01-01T00:00:00Z",
        "this machine's clock reads as the epoch, so the assertion below proves nothing"
    );
    for (entry, event) in [("append", &plain), ("append_hooked", &hooked)] {
        assert!(
            event.ts >= before && event.ts <= after,
            "{entry}: returned ts `{}` is not a time this append could have \
             happened at ({before}..={after})",
            event.ts
        );
    }
    let written = appended_timestamps(&path, 0);
    assert_eq!(
        written,
        vec![plain.ts.clone(), hooked.ts.clone()],
        "the persisted ts is not the returned one"
    );
    for stamp in &written {
        assert!(
            stamp.as_str() >= before.as_str() && stamp.as_str() <= after.as_str(),
            "persisted ts `{stamp}` is outside ({before}..={after})"
        );
        assert_eq!(stamp.len(), "2026-08-21T00:00:00Z".len(), "the fixed shape");
    }
}
pub(super) fn the_legacy_append_returns_the_event_a_replay_of_this_log_yields() {
    let path = log_path("readback");
    let mut warnings = Vec::new();
    let mut log =
        EventLog::open(EventSite::LegacyOpenLog, &path, &mut warnings).expect("open the log");

    let constructed = lossy_duration_attempt();
    assert_eq!(
        duration_of(&constructed),
        LOSSY_CONSTRUCTED,
        "the fixture carries the sub-millisecond duration"
    );
    let returned = log
        .append(EventSite::LegacyAppend, constructed.clone())
        .expect("append");
    let returned_hooked = log
        .append_hooked(
            EventSite::LegacyAppend,
            constructed.clone(),
            &mut NoEventHooks,
        )
        .expect("append_hooked");

    let mut replay_warnings = Vec::new();
    let replayed = crate::events::read_all(&path, &mut replay_warnings).expect("replay this log");
    assert!(
        replay_warnings.is_empty(),
        "a clean log replays without warnings"
    );
    assert_eq!(replayed.len(), 2, "two appends, two events");
    for (entry, event) in [("append", &returned), ("append_hooked", &returned_hooked)] {
        assert_eq!(
            duration_of(&event.body),
            LOSSY_AS_READ_BACK,
            "{entry}: the constructed duration survived the append, so live state \
             holds more than a replay can restore"
        );
        assert_ne!(
            duration_of(&event.body),
            LOSSY_CONSTRUCTED,
            "{entry}: the returned event is the constructed one"
        );
    }
    for (index, event) in replayed.iter().enumerate() {
        let returned = if index == 0 {
            &returned
        } else {
            &returned_hooked
        };
        assert_eq!(
            event.body, returned.body,
            "line {index}: the replayed event differs from the returned one"
        );
        assert_eq!(&event.ts, &returned.ts, "line {index}: and so does its ts");
    }
}
fn declared_kill_points() -> BTreeSet<SubEffectPoint> {
    EventSite::ALL
        .iter()
        .flat_map(|site| site.sub_effects())
        .filter(|point| point.modes().contains(&InjectionMode::Kill))
        .copied()
        .collect()
}
pub(super) fn every_kill_point_the_inventory_declares_has_a_case_and_no_case_is_invented() {
    let declared = declared_kill_points();
    assert_eq!(
        declared,
        BTreeSet::from([
            SubEffectPoint::Create,
            SubEffectPoint::TruncateTornTail,
            SubEffectPoint::SyncPrefix,
            SubEffectPoint::Written,
            SubEffectPoint::Synced,
        ]),
        "the frozen inventory's kill points moved: {declared:?}"
    );
    let covered: BTreeSet<SubEffectPoint> = KILL_CASES.iter().map(|(_, point, _)| *point).collect();
    assert_eq!(
        covered, declared,
        "every declared kill point needs a case and no case may invent one"
    );
    assert_eq!(
        KILL_CASES.len(),
        6,
        "six cells over five points: `Written`'s one kill entry tables two durable shapes"
    );
    assert_eq!(
        KILL_CASES
            .iter()
            .map(|(case, _, _)| *case)
            .collect::<BTreeSet<_>>()
            .len(),
        6,
        "six distinct case names, or the helper cannot tell them apart"
    );
    assert!(
        !KILL_CASES
            .iter()
            .any(|(_, point, _)| *point == SubEffectPoint::WrittenFull),
        "`WrittenFull` declares no kill mode, and a case for it would manufacture a coverage \
         obligation the design does not make"
    );
}
