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
    LOSSY_AS_READ_BACK, LOSSY_CONSTRUCTED, Witness, append_site_lines, appended_timestamps, commit,
    duration_of, log_path, lossy_duration_attempt, open_grid, run_started_event, scratch,
    topology_line,
};
use crate::events::RunSchemaUpgraded;
use crate::topology::schema::TOPOLOGY_SCHEMA;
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
/// Whether `message` holds `words` as words of its own. An occurrence that a letter or digit
/// runs into from before, or a digit runs on from after, names a different number: `schema 4`
/// inside `schema 42`, or `3 -> 2` inside `13 -> 23`.
fn says(message: &str, words: &str) -> bool {
    message.match_indices(words).any(|(start, _)| {
        let before = message
            .get(..start)
            .and_then(|head| head.chars().next_back());
        let after = message
            .get(start + words.len()..)
            .and_then(|tail| tail.chars().next());
        !before.is_some_and(char::is_alphanumeric)
            && !after.is_some_and(|next| next.is_ascii_digit())
    })
}
fn legacy_started(schema: u32) -> EventBody {
    let mut body = crate::events::tests::started();
    let EventBody::RunStarted { data } = &mut body else {
        panic!("schema {schema}: `started()` builds a `run_started`");
    };
    data.schema = schema;
    body
}
fn legacy_upgrade(from: u32, to: u32) -> EventBody {
    EventBody::RunSchemaUpgraded {
        data: RunSchemaUpgraded { from, to },
    }
}
/// Appends `body` through a fresh legacy handle on a file of its own, with a `Witness`, and
/// returns every way the append was not a clean refusal that says `words`: accepted, refused
/// for another reason, reached a hook, wrote a byte, or poisoned the handle.
fn legacy_refusal_faults(words: &str, body: EventBody) -> Vec<String> {
    let path = log_path("legacy-schema-refused");
    let mut warnings = Vec::new();
    let mut log = EventLog::open(EventSite::LegacyOpenLog, &path, &mut warnings)
        .unwrap_or_else(|error| panic!("{words}: a legacy handle: {error}"));
    let mut witness = Witness::default();
    let outcome = log.append_hooked(EventSite::LegacyAppend, body, &mut witness);
    let mut faults = Vec::new();
    match &outcome {
        Err(UpstrokeError::EventLog {
            path: named,
            message,
        }) => {
            if !says(message, words) {
                faults.push(format!(
                    "{words}: the refusal does not say `{words}`: {message}"
                ));
            }
            if named.as_path() != &*path {
                faults.push(format!(
                    "{words}: the refusal names {}, not the log {}",
                    named.display(),
                    path.display()
                ));
            }
        }
        Err(other) => faults.push(format!(
            "{words}: refused, but not as an event-log refusal: {other:?}"
        )),
        Ok(event) => faults.push(format!(
            "{words}: the append was accepted and returned a `{}`",
            event.body.kind()
        )),
    }
    if !witness.phases.is_empty() {
        faults.push(format!(
            "{words}: the append reached the hook phases {:?}",
            witness.phases
        ));
    }
    if !witness.offered.is_empty() || !witness.at_consult.is_empty() {
        faults.push(format!(
            "{words}: the append consulted the points {:?}",
            witness.offered
        ));
    }
    match fs::read(&path) {
        Ok(bytes) if bytes.is_empty() => {}
        Ok(bytes) => faults.push(format!(
            "{words}: the log holds {} byte(s): {}",
            bytes.len(),
            String::from_utf8_lossy(&bytes)
        )),
        Err(error) => faults.push(format!("{words}: the log does not read back: {error}")),
    }
    if let Some(point) = log.poisoned_at() {
        faults.push(format!(
            "{words}: the refusal poisoned the handle at `{}`",
            point.name()
        ));
    }
    faults
}
/// Appends `body` through a fresh legacy handle on a file of its own, asserts that the append
/// went through both hook phases and that the log reads back as exactly the one event it
/// returned, with `body` unchanged, and returns what `read_all` read.
fn legacy_accepted_read_back(words: &str, body: EventBody) -> Vec<Event> {
    let path = log_path("legacy-schema-accepted");
    let mut warnings = Vec::new();
    let mut log = EventLog::open(EventSite::LegacyOpenLog, &path, &mut warnings)
        .unwrap_or_else(|error| panic!("{words}: a legacy handle: {error}"));
    let mut witness = Witness::default();
    let written = log
        .append_hooked(EventSite::LegacyAppend, body.clone(), &mut witness)
        .unwrap_or_else(|error| {
            panic!("{words}: a legacy reader reads it, yet it was refused: {error}")
        });
    assert_eq!(
        witness.phases,
        vec![
            (EventSite::LegacyAppend, HookPhase::Before),
            (EventSite::LegacyAppend, HookPhase::After)
        ],
        "{words}: an accepted append goes through both hook phases"
    );
    assert_eq!(
        log.poisoned_at(),
        None,
        "{words}: an accepted append does not poison"
    );
    let read = crate::events::read_all(&path, &mut warnings)
        .unwrap_or_else(|error| panic!("{words}: the log reads back: {error}"));
    assert!(
        warnings.is_empty(),
        "{words}: a clean log warns about nothing: {warnings:?}"
    );
    assert_eq!(
        read,
        vec![written],
        "{words}: one append, one event, the one the append returned"
    );
    assert_eq!(
        read.first().map(|event| &event.body),
        Some(&body),
        "{words}: the body read back is the body appended"
    );
    read
}
pub(super) fn a_legacy_run_start_at_a_schema_no_run_can_be_read_at_is_refused_and_writes_nothing() {
    let faults: Vec<String> = [0, 4, 5, u32::MAX]
        .into_iter()
        .flat_map(|schema| {
            legacy_refusal_faults(&format!("schema {schema}"), legacy_started(schema))
        })
        .collect();
    assert!(
        faults.is_empty(),
        "a legacy run_started recording a schema no run can be read at was not refused \
         cleanly:\n{}",
        faults.join("\n")
    );

    for schema in [1, 2, 3] {
        let words = format!("schema {schema}");
        let read = legacy_accepted_read_back(&words, legacy_started(schema));
        assert!(
            matches!(
                read.as_slice(),
                [Event { body: EventBody::RunStarted { data }, .. }] if data.schema == schema
            ),
            "{words}: `read_all` returns one run_started recording schema {schema}: {read:?}"
        );
    }
}
pub(super) fn a_legacy_upgrade_that_leaves_no_readable_run_is_refused_and_writes_nothing() {
    let faults: Vec<String> = [
        (3, 4),
        (2, 4),
        (1, u32::MAX),
        (3, 3),
        (3, 2),
        (0, 1),
        (0, 2),
        (0, 3),
    ]
    .into_iter()
    .flat_map(|(from, to)| {
        legacy_refusal_faults(&format!("{from} -> {to}"), legacy_upgrade(from, to))
    })
    .collect();
    assert!(
        faults.is_empty(),
        "a legacy run_schema_upgraded that leaves no readable run was not refused cleanly:\n{}",
        faults.join("\n")
    );

    for (from, to) in [(1, 2), (1, 3), (2, 3)] {
        let words = format!("{from} -> {to}");
        let read = legacy_accepted_read_back(&words, legacy_upgrade(from, to));
        assert!(
            matches!(
                read.as_slice(),
                [Event { body: EventBody::RunSchemaUpgraded { data }, .. }]
                    if data.from == from && data.to == to
            ),
            "{words}: `read_all` returns one run_schema_upgraded {from} -> {to}: {read:?}"
        );
    }
}
/// The run id the reader's run directory is named for, and the one its `run_started` records.
const READ_RUN_ID: &str = "01J8ZQKB2M7NC5PQR0TVWXYZ12";
/// The schema numbers the writer and the readers are both asked about.
const SCHEMA_NUMBERS: [u32; 7] = [0, 1, 2, 3, 4, 5, u32::MAX];
/// A legacy `run_started` at `schema` that records [`READ_RUN_ID`].
fn run_started_at(schema: u32) -> EventBody {
    let mut body = legacy_started(schema);
    let EventBody::RunStarted { data } = &mut body else {
        panic!("schema {schema}: `legacy_started` builds a `run_started`");
    };
    data.run_id = READ_RUN_ID.to_owned();
    body
}
/// The writer's answer: a fresh legacy handle on an empty file of its own accepts `body`.
fn the_older_append_accepts(words: &str, body: EventBody) -> bool {
    let path = log_path("legacy-schema-writer");
    let mut warnings = Vec::new();
    let mut log = EventLog::open(EventSite::LegacyOpenLog, &path, &mut warnings)
        .unwrap_or_else(|error| panic!("{words}: a legacy handle: {error}"));
    log.append(EventSite::LegacyAppend, body).is_ok()
}
/// The readers' answer: a run directory in a scratch tree whose event log holds `bodies` as
/// plain lines, written here and not through the writer, is found by run discovery, and
/// `read_all` followed by `replay` accepts what it holds.
fn a_run_can_be_read_with(words: &str, bodies: Vec<EventBody>) -> bool {
    let tree = scratch("legacy-schema-reader");
    let mut lines = Vec::new();
    for body in bodies {
        let line = serde_json::to_string(&Event::now(body))
            .unwrap_or_else(|error| panic!("{words}: the event serializes: {error}"));
        lines.extend_from_slice(line.as_bytes());
        lines.push(b'\n');
    }
    let planted =
        crate::rundir::public_dir(tree.path(), READ_RUN_ID).join(crate::rundir::EVENT_LOG);
    crate::workspace_manager::fixture::write_file(&planted, &lines);

    let found = match crate::rundir::resolve_run_id(tree.path(), READ_RUN_ID) {
        Ok(found) if found == READ_RUN_ID => found,
        _ => return false,
    };
    let log = crate::rundir::public_dir(tree.path(), &found).join(crate::rundir::EVENT_LOG);
    let mut warnings = Vec::new();
    crate::events::read_all(&log, &mut warnings)
        .and_then(|events| crate::events::replay(events, vec!["t1".to_owned()], &log))
        .is_ok()
}
/// What the two answers about one number or pair say when they differ, and `None` when they
/// agree.
fn disagreement(words: &str, kind: &str, written: bool, read: bool) -> Option<String> {
    (written != read).then(|| {
        format!(
            "{words}: the older append {} this `{kind}`, and a run {} be read with it",
            if written { "accepts" } else { "refuses" },
            if read { "can" } else { "cannot" }
        )
    })
}
pub(super) fn the_older_append_accepts_a_schema_number_exactly_when_a_run_can_be_read_with_it() {
    let mut disagreements = Vec::new();
    let mut readable_starts = Vec::new();
    let mut readable_upgrades = Vec::new();

    for schema in SCHEMA_NUMBERS {
        let words = format!("schema {schema}");
        let written = the_older_append_accepts(&words, run_started_at(schema));
        let read = a_run_can_be_read_with(&words, vec![run_started_at(schema)]);
        if read {
            readable_starts.push(schema);
        }
        disagreements.extend(disagreement(&words, "run_started", written, read));
    }
    for from in SCHEMA_NUMBERS {
        for to in SCHEMA_NUMBERS {
            let words = format!("{from} -> {to}");
            let written = the_older_append_accepts(&words, legacy_upgrade(from, to));
            let read = a_run_can_be_read_with(
                &words,
                vec![run_started_at(from), legacy_upgrade(from, to)],
            );
            if read {
                readable_upgrades.push((from, to));
            }
            disagreements.extend(disagreement(&words, "run_schema_upgraded", written, read));
        }
    }

    assert_eq!(
        readable_starts,
        [1, 2, 3],
        "the control: of {SCHEMA_NUMBERS:?} the readers accept a run that starts at schema 1, 2 \
         and 3 and at no other, and they accepted starts at {readable_starts:?}"
    );
    assert_eq!(
        readable_upgrades,
        [(1, 2), (1, 3), (2, 3)],
        "the control: of the pairs of {SCHEMA_NUMBERS:?} the readers accept the upgrades 1 -> 2, \
         1 -> 3 and 2 -> 3 and no other, and they accepted {readable_upgrades:?}"
    );
    assert!(
        disagreements.is_empty(),
        "the older append and the readers disagree about {} number(s) or pair(s):\n{}",
        disagreements.len(),
        disagreements.join("\n")
    );
}
pub(super) fn a_topology_line_cannot_carry_a_schema_the_topology_reader_refuses() {
    let mut faults = Vec::new();
    for schema in [0, 1, 3, 5, u32::MAX] {
        let words = format!("schema {schema}");
        let mut event = run_started_event();
        let TopologyEventBody::RunStarted { data } = &mut event.body else {
            panic!("{words}: `run_started_event` builds a `run_started`");
        };
        data.schema = schema;
        match TopologyLine::round_trip(&event) {
            Err(UpstrokeError::EventLog { path, message }) => {
                if !says(&message, &words) {
                    faults.push(format!(
                        "{words}: the refusal does not say `{words}`: {message}"
                    ));
                }
                if !path.as_os_str().is_empty() {
                    faults.push(format!(
                        "{words}: a line names no log, yet the refusal names {}",
                        path.display()
                    ));
                }
            }
            Err(other) => faults.push(format!(
                "{words}: refused, but not as an event-log refusal: {other:?}"
            )),
            Ok((line, _)) => faults.push(format!(
                "{words}: became a `{}` line of {} byte(s) for `Event.{}`",
                line.kind(),
                line.committed_bytes().len(),
                line.site().name()
            )),
        }
    }
    assert!(
        faults.is_empty(),
        "a schema-4 run_started recording a schema the topology reader refuses became a line:\n{}",
        faults.join("\n")
    );

    let words = format!("schema {TOPOLOGY_SCHEMA}");
    let event = run_started_event();
    let TopologyEventBody::RunStarted { data } = &event.body else {
        panic!("{words}: `run_started_event` builds a `run_started`");
    };
    assert_eq!(
        data.schema, TOPOLOGY_SCHEMA,
        "{words}: the fixture records the topology schema"
    );
    let (line, _) = TopologyLine::round_trip(&event).unwrap_or_else(|error| {
        panic!("{words}: the topology reader reads it, yet it was refused: {error}")
    });
    let wire = serde_json::to_string(&event)
        .unwrap_or_else(|error| panic!("{words}: the event serializes: {error}"));
    assert_eq!(
        line.committed_bytes(),
        format!("{wire}\n").as_bytes(),
        "{words}: the line is the event's own wire form and its commit marker, as before"
    );
    assert_eq!(
        line.site(),
        EventSite::AppendFirst,
        "{words}: a run_started opens the log"
    );
    let path = log_path("topology-schema-accepted");
    let mut warnings = Vec::new();
    let mut log = EventLog::open(EventSite::OpenLog, &path, &mut warnings)
        .unwrap_or_else(|error| panic!("{words}: a shared handle: {error}"));
    log.append_topology(EventSite::AppendFirst, &line)
        .unwrap_or_else(|error| panic!("{words}: `Event.AppendFirst` refused the line: {error}"));
    assert_eq!(
        fs::read(&path).unwrap_or_else(|error| panic!("{words}: the log reads back: {error}")),
        line.committed_bytes(),
        "{words}: the log holds exactly the line's committed bytes"
    );
}
