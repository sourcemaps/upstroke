//! Append-only JSONL event log funnel (`EventLog`, `LogTail`, `read_all`).
//!
//! Compile-time boundaries (verified by `every_declared_build_refusal_fails_for_the_reason_it_declares`):
//!
//! ```compile_fail,E0616
//! use std::path::Path;
//! use upstroke::events::EventLog;
//! use upstroke::topology::effects::EventSite;
//!
//! let mut warnings = Vec::new();
//! let log = EventLog::open(EventSite::OpenLog, Path::new("events.jsonl"), &mut warnings)
//!     .expect("open");
//! let mut handle = log.file;
//! ```
//!
//! ```compile_fail,E0308
//! use std::path::Path;
//! use upstroke::events::EventLog;
//! use upstroke::topology::effects::EventSite;
//! use upstroke::topology::events::{DeferWaitElapsed4, TopologyEvent, TopologyEventBody};
//!
//! let event = TopologyEvent {
//!     ts: "2026-08-20T09:41:02Z".to_owned(),
//!     body: TopologyEventBody::DeferWaitElapsed {
//!         data: DeferWaitElapsed4 { waited_ms: 1, round: 1 },
//!     },
//! };
//! let mut warnings = Vec::new();
//! let mut log = EventLog::open(EventSite::LegacyOpenLog, Path::new("events.jsonl"), &mut warnings)
//!     .expect("open");
//! log.append(EventSite::LegacyAppend, event).expect("append");
//! ```
//!
//! ```compile_fail,E0451
//! use upstroke::events::log::TopologyLine;
//! use upstroke::topology::effects::EventSite;
//!
//! let line = TopologyLine {
//!     committed: "{\"ts\":\"now\"}\n".to_owned(),
//!     kind: "run_started",
//!     site: EventSite::AppendFirst,
//! };
//! ```

// Allowlist placement: the funnel section of `effects/allowlist.toml`, which
// carries this module's review clause. `effect_site_inventory.mechanism` (2).
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use super::{Event, EventBody};
use crate::error::UpstrokeError;
use crate::topology::effects::{
    EffectSiteId, EventSite, HookHarness, HookPhase, Injection, InjectionMode, SubEffectPoint,
};
use crate::topology::events::{TopologyEvent, TopologyEventBody};
use crate::topology::fold::{FrozenInputs, TopologyFold};
use crate::topology::schema::{
    LATEST_LEGACY_SCHEMA, MAX_READABLE_SCHEMA, ReaderSelection, check_upgrade_transition,
    select_for_schema,
};
use crate::util::{DurabilityLedger, DurableStep};

pub trait EventHooks {
    fn phase(&mut self, _site: EventSite, _phase: HookPhase) {}

    fn point(
        &mut self,
        _site: EventSite,
        _point: SubEffectPoint,
        _mode: InjectionMode,
    ) -> Injection {
        Injection::Proceed
    }

    fn written_kill_shape(&mut self, _site: EventSite) -> WrittenShape {
        WrittenShape::Complete
    }

    fn durability_ledger(&self) -> DurabilityLedger {
        DurabilityLedger::off()
    }

    fn synced(&mut self, _record: &SyncRecord) {}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WrittenShape {
    Torn,
    Complete,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncRecord {
    pub site: EventSite,
    pub point: SubEffectPoint,
    pub target: SyncTarget,
    pub len: u64,
    pub path: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncTarget {
    LogFile,
    LogDirectory,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct NoEventHooks;

impl EventHooks for NoEventHooks {}

#[derive(Debug, Clone)]
pub struct HarnessEventHooks {
    harness: crate::observations::Exported,
    ledger: DurabilityLedger,
    syncs: Arc<Mutex<Vec<SyncRecord>>>,
    written: WrittenShape,
}

impl HarnessEventHooks {
    #[must_use]
    pub fn new(harness: Arc<Mutex<HookHarness>>) -> Self {
        Self {
            harness: crate::observations::Exported::new(harness),
            ledger: DurabilityLedger::off(),
            syncs: Arc::new(Mutex::new(Vec::new())),
            written: WrittenShape::Complete,
        }
    }

    #[must_use]
    pub fn harness(&self) -> &Arc<Mutex<HookHarness>> {
        self.harness.harness()
    }

    #[must_use]
    pub fn recording_durability(mut self) -> Self {
        self.ledger = DurabilityLedger::recording();
        self
    }

    #[must_use]
    pub fn with_written_kill_shape(mut self, shape: WrittenShape) -> Self {
        self.written = shape;
        self
    }

    #[must_use]
    pub fn ledger(&self) -> DurabilityLedger {
        self.ledger.clone()
    }

    #[must_use]
    pub fn syncs(&self) -> Vec<SyncRecord> {
        self.syncs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl EventHooks for HarnessEventHooks {
    fn phase(&mut self, site: EventSite, phase: HookPhase) {
        self.harness.hook(EffectSiteId::Event(site), phase);
    }

    fn point(&mut self, site: EventSite, point: SubEffectPoint, mode: InjectionMode) -> Injection {
        self.harness
            .hook(EffectSiteId::Event(site), HookPhase::Point { point, mode })
    }

    fn durability_ledger(&self) -> DurabilityLedger {
        self.ledger.clone()
    }

    fn synced(&mut self, record: &SyncRecord) {
        self.syncs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(record.clone());
    }

    fn written_kill_shape(&mut self, _site: EventSite) -> WrittenShape {
        self.written
    }
}

fn apply(
    injection: Injection,
    site: EventSite,
    point: SubEffectPoint,
    path: &Path,
) -> Result<(), UpstrokeError> {
    match injection {
        Injection::Proceed => Ok(()),
        Injection::Kill => std::process::abort(),
        Injection::Error => Err(injected(site, point, path)),
    }
}

fn injected(site: EventSite, point: SubEffectPoint, path: &Path) -> UpstrokeError {
    UpstrokeError::EventLog {
        path: path.to_path_buf(),
        message: format!(
            "{INJECTED_PREFIX}`{}` was made to return an error at its `{}` point",
            EffectSiteId::Event(site),
            point.name()
        ),
    }
}

pub const INJECTED_PREFIX: &str = "simulated fault: ";

#[derive(Debug)]
pub struct EventLog {
    path: PathBuf,
    file: File,
    opened_at: EventSite,
    poisoned: Option<(EventSite, SubEffectPoint)>,
}

impl EventLog {
    pub fn open(
        site: EventSite,
        path: &Path,
        warnings: &mut Vec<String>,
    ) -> Result<Self, UpstrokeError> {
        Self::open_hooked(site, path, warnings, &mut NoEventHooks)
    }

    pub fn open_hooked(
        site: EventSite,
        path: &Path,
        warnings: &mut Vec<String>,
        hooks: &mut dyn EventHooks,
    ) -> Result<Self, UpstrokeError> {
        Self::open_with_prefix(site, path, warnings, hooks).map(|(log, _)| log)
    }

    fn open_with_prefix(
        site: EventSite,
        path: &Path,
        warnings: &mut Vec<String>,
        hooks: &mut dyn EventHooks,
    ) -> Result<(Self, Vec<u8>), UpstrokeError> {
        match site {
            EventSite::OpenLog => {
                hooks.phase(site, HookPhase::Before);
                let opened = Self::open_funnel(site, path, None, warnings, hooks, open_log)
                    .map_err(|(_, error)| error);
                if opened.is_ok() {
                    hooks.phase(site, HookPhase::After);
                }
                opened
            }
            EventSite::LegacyOpenLog => {
                hooks.phase(site, HookPhase::Before);
                let opened = Self::open_legacy(site, path, warnings);
                if opened.is_ok() {
                    hooks.phase(site, HookPhase::After);
                }
                opened
            }
            other => Err(wrong_site(other, path, "an open site", OPEN_SITES)),
        }
    }

    fn open_legacy(
        site: EventSite,
        path: &Path,
        warnings: &mut Vec<String>,
    ) -> Result<(Self, Vec<u8>), UpstrokeError> {
        let io = |source| UpstrokeError::Io {
            path: path.to_path_buf(),
            source,
        };
        let mut prefix = Vec::new();
        match crate::util::read_file_bounded(path) {
            Ok(existing) if !existing.is_empty() && existing.last() != Some(&b'\n') => {
                let keep = existing
                    .iter()
                    .rposition(|byte| *byte == b'\n')
                    .map_or(0, |index| index + 1);
                OpenOptions::new()
                    .write(true)
                    .open(path)
                    .map_err(io)?
                    .set_len(keep as u64)
                    .map_err(io)?;
                warnings.push(torn_tail_warning(path, existing.len() - keep));
                prefix.extend_from_slice(&existing[..keep]);
            }
            Ok(existing) => prefix = existing,
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => {}
            Err(source) => return Err(io(source)),
        }
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(io)?;
        Ok((
            Self {
                path: path.to_path_buf(),
                file,
                opened_at: site,
                poisoned: None,
            },
            prefix,
        ))
    }

    /// Opens the log through `open` where that open could change it: to cut a torn tail and to
    /// append.
    fn open_funnel(
        site: EventSite,
        path: &Path,
        committed_first_line_sha256: Option<&str>,
        warnings: &mut Vec<String>,
        hooks: &mut dyn EventHooks,
        open: impl Fn(&OpenOptions, &Path) -> std::io::Result<File>,
    ) -> Result<(Self, Vec<u8>), (BarrierStep, UpstrokeError)> {
        let io = |source| {
            (
                BarrierStep::OpenLog,
                UpstrokeError::Io {
                    path: path.to_path_buf(),
                    source,
                },
            )
        };
        let unproven = |message| {
            (
                BarrierStep::ProvePrefixStable,
                UpstrokeError::Refused { message },
            )
        };
        let existing = match crate::util::read_file_bounded(path) {
            Ok(existing) => Some(existing),
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => None,
            Err(source) => return Err(io(source)),
        };
        if let Some(expected) = committed_first_line_sha256 {
            // A committed opening authorizes repair only of the file carrying it.
            let found = existing.as_deref().unwrap_or_default();
            committed_opening_detail(found, expected).map_err(unproven)?;
        }
        let created = existing.is_none();
        let mut prefix = existing.unwrap_or_default();
        let keep = prefix
            .iter()
            .rposition(|byte| *byte == b'\n')
            .map_or(0, |index| index + 1);
        let torn = prefix.len() - keep;
        let truncated = torn > 0;

        if truncated {
            let mut options = OpenOptions::new();
            options
                .write(true)
                .read(committed_first_line_sha256.is_some());
            let mut cutter = open(&options, path).map_err(io)?;
            if let Some(expected) = committed_first_line_sha256 {
                // The path may name another file by now. Only the one that was read is cut.
                let found = read_opened_bounded(&mut cutter).map_err(io)?;
                committed_opening_detail(&found, expected)
                    .and_then(|()| compare_prefix(&found, &prefix, "log read before the cut"))
                    .map_err(unproven)?;
            }
            cutter.set_len(keep as u64).map_err(io)?;
            drop(cutter);
            hooks
                .durability_ledger()
                .record(DurableStep::Truncated, path, keep as u64);
            warnings.push(torn_tail_warning(path, torn));
            prefix.truncate(keep);
            for mode in InjectionMode::ALL {
                apply(
                    hooks.point(site, SubEffectPoint::TruncateTornTail, *mode),
                    site,
                    SubEffectPoint::TruncateTornTail,
                    path,
                )
                .map_err(|error| (BarrierStep::OpenLog, error))?;
            }
        }

        // Without a commit record this may be the first open, which creates the log.
        let mut options = OpenOptions::new();
        if committed_first_line_sha256.is_none() {
            options.create(true);
        }
        options
            .read(committed_first_line_sha256.is_some())
            .append(true);
        let file = open(&options, path).map_err(io)?;

        if created {
            sync_directory(path, hooks, site, SubEffectPoint::Create)
                .map_err(|error| (BarrierStep::OpenLog, error))?;
            for mode in InjectionMode::ALL {
                apply(
                    hooks.point(site, SubEffectPoint::Create, *mode),
                    site,
                    SubEffectPoint::Create,
                    path,
                )
                .map_err(|error| (BarrierStep::OpenLog, error))?;
            }
        }

        for mode in InjectionMode::ALL {
            apply(
                hooks.point(site, SubEffectPoint::SyncPrefix, *mode),
                site,
                SubEffectPoint::SyncPrefix,
                path,
            )
            .map_err(|error| (BarrierStep::SyncPrefix, error))?;
        }
        sync_log_file(&file, path, hooks, site)
            .map_err(|error| (BarrierStep::SyncPrefix, error))?;
        if truncated {
            sync_directory(path, hooks, site, SubEffectPoint::SyncPrefix)
                .map_err(|error| (BarrierStep::SyncPrefix, error))?;
        }

        Ok((
            Self {
                path: path.to_path_buf(),
                file,
                opened_at: site,
                poisoned: None,
            },
            prefix,
        ))
    }

    pub fn append(&mut self, site: EventSite, body: EventBody) -> Result<Event, UpstrokeError> {
        self.append_hooked(site, body, &mut NoEventHooks)
    }

    /// Appends one schema-1..3 event at `Event.LegacyAppend` and returns it as a replay of this
    /// log reads it back.
    ///
    /// # Errors
    ///
    /// Returns `UpstrokeError::EventLog` naming this log when the site is not
    /// `Event.LegacyAppend`, the handle was not opened at `Event.LegacyOpenLog`, or the handle is
    /// poisoned. It refuses the same way a `run_started` at schema 0, because run discovery finds
    /// a run only when its log starts at schema 1 or later; a `run_started` above
    /// `LATEST_LEGACY_SCHEMA`, because the legacy reader reads no schema above it; a
    /// `run_schema_upgraded` from schema 0, because no run is ever at schema 0; and any other
    /// `run_schema_upgraded` that `check_upgrade_transition` refuses, because the legacy reader
    /// refuses every log that holds one. That refusal names `schema <n>` or `<from> -> <to>`,
    /// reaches no hook, writes no byte and does not poison the handle. The check looks only at
    /// the numbers this one event carries: it does not compare an upgrade's `from` with the
    /// schema the log is at, because the handle does not keep that schema, and a replay refuses
    /// such a log. Past those checks, an event that does not survive its own wire format is an
    /// `UpstrokeError::EventLog`, and a failed or injected write, flush or sync poisons the
    /// handle.
    pub fn append_hooked(
        &mut self,
        site: EventSite,
        body: EventBody,
        hooks: &mut dyn EventHooks,
    ) -> Result<Event, UpstrokeError> {
        if site != EventSite::LegacyAppend {
            return Err(wrong_site(
                site,
                &self.path,
                "the schema-1..3 append site",
                &[EventSite::LegacyAppend],
            ));
        }
        self.check_scope(site)?;
        self.check_poison()?;
        check_legacy_schema(&body, &self.path)?;
        hooks.phase(site, HookPhase::Before);
        let event = Event::now(body);
        let mut line = serde_json::to_string(&event).map_err(|e| UpstrokeError::EventLog {
            path: self.path.clone(),
            message: format!("serializing {}: {e}", event.body.kind()),
        })?;
        let written = serde_json::from_str(&line).map_err(|e| UpstrokeError::EventLog {
            path: self.path.clone(),
            message: format!(
                "{} does not survive its own wire format ({e}); the log could not be replayed",
                event.body.kind()
            ),
        })?;
        line.push('\n');
        self.write_committed(site, line.as_bytes(), hooks)?;
        hooks.phase(site, HookPhase::After);
        Ok(written)
    }

    pub fn append_topology(
        &mut self,
        site: EventSite,
        line: &TopologyLine,
    ) -> Result<(), UpstrokeError> {
        self.append_topology_hooked(site, line, &mut NoEventHooks)
    }

    pub fn append_topology_hooked(
        &mut self,
        site: EventSite,
        line: &TopologyLine,
        hooks: &mut dyn EventHooks,
    ) -> Result<(), UpstrokeError> {
        if !TOPOLOGY_APPEND_SITES.contains(&site) {
            return Err(wrong_site(
                site,
                &self.path,
                "a schema-4 append site",
                TOPOLOGY_APPEND_SITES,
            ));
        }
        self.check_scope(site)?;
        if line.site() != site {
            return Err(UpstrokeError::EventLog {
                path: self.path.clone(),
                message: format!(
                    "`{}` belongs at `Event.{}`, not `Event.{}`; filing it under the wrong site \
                     would file its faults under the wrong registry coordinate",
                    line.kind(),
                    line.site().name(),
                    site.name()
                ),
            });
        }
        self.check_poison()?;
        hooks.phase(site, HookPhase::Before);
        self.write_committed(site, line.committed_bytes(), hooks)?;
        hooks.phase(site, HookPhase::After);
        Ok(())
    }

    fn write_committed(
        &mut self,
        site: EventSite,
        bytes: &[u8],
        hooks: &mut dyn EventHooks,
    ) -> Result<(), UpstrokeError> {
        let ledger = hooks.durability_ledger();
        if hooks.point(site, SubEffectPoint::Written, InjectionMode::ErrorReturn)
            == Injection::Error
        {
            let cut = torn_cut(bytes);
            let partial =
                self.write_or_poison(site, &bytes[..cut], SubEffectPoint::Written, &ledger);
            self.poisoned = Some((site, SubEffectPoint::Written));
            return Err(partial
                .err()
                .unwrap_or_else(|| injected(site, SubEffectPoint::Written, &self.path)));
        }

        match hooks.written_kill_shape(site) {
            WrittenShape::Torn => {
                let cut = torn_cut(bytes);
                self.write_or_poison(site, &bytes[..cut], SubEffectPoint::Written, &ledger)?;
                self.at_point(hooks, site, SubEffectPoint::Written, InjectionMode::Kill)?;
                self.write_or_poison(site, &bytes[cut..], SubEffectPoint::Written, &ledger)?;
            }
            WrittenShape::Complete => {
                self.write_or_poison(site, bytes, SubEffectPoint::Written, &ledger)?;
                self.at_point(hooks, site, SubEffectPoint::Written, InjectionMode::Kill)?;
            }
        }

        self.at_point(
            hooks,
            site,
            SubEffectPoint::WrittenFull,
            InjectionMode::ErrorReturn,
        )?;
        let flushed = self.file.flush();
        ledger.record(DurableStep::Flushed, &self.path, 0);
        if let Err(error) = flushed {
            self.poisoned = Some((site, SubEffectPoint::WrittenFull));
            return Err(self.io(error));
        }

        let synced = self.file.sync_data();
        let durable = self.file.metadata().map(|meta| meta.len()).unwrap_or(0);
        ledger.record(DurableStep::SyncedData, &self.path, durable);
        if let Err(error) = synced {
            self.poisoned = Some((site, SubEffectPoint::Synced));
            return Err(self.io(error));
        }
        for mode in InjectionMode::ALL {
            self.at_point(hooks, site, SubEffectPoint::Synced, *mode)?;
        }
        Ok(())
    }

    fn at_point(
        &mut self,
        hooks: &mut dyn EventHooks,
        site: EventSite,
        point: SubEffectPoint,
        mode: InjectionMode,
    ) -> Result<(), UpstrokeError> {
        let answer = hooks.point(site, point, mode);
        if answer == Injection::Proceed {
            return Ok(());
        }
        self.poisoned = Some((site, point));
        apply(answer, site, point, &self.path)
    }

    fn io(&self, source: std::io::Error) -> UpstrokeError {
        UpstrokeError::Io {
            path: self.path.clone(),
            source,
        }
    }

    fn write_or_poison(
        &mut self,
        site: EventSite,
        bytes: &[u8],
        point: SubEffectPoint,
        ledger: &DurabilityLedger,
    ) -> Result<(), UpstrokeError> {
        let written = self.file.write_all(bytes);
        ledger.record(DurableStep::Wrote, &self.path, bytes.len() as u64);
        if let Err(error) = written {
            self.poisoned = Some((site, point));
            return Err(self.io(error));
        }
        Ok(())
    }

    fn check_scope(&self, site: EventSite) -> Result<(), UpstrokeError> {
        let legacy_handle = self.opened_at == EventSite::LegacyOpenLog;
        let legacy_append = site == EventSite::LegacyAppend;
        if legacy_handle == legacy_append {
            return Ok(());
        }
        Err(UpstrokeError::EventLog {
            path: self.path.clone(),
            message: format!(
                "a handle opened at `Event.{}` does not accept `Event.{}`: mixing the scopes would \
                 put schema-4 lines in a schema-3 log, and would let a legacy append report \
                 coverage for a Shared site",
                self.opened_at.name(),
                site.name()
            ),
        })
    }

    fn check_poison(&self) -> Result<(), UpstrokeError> {
        match self.poisoned {
            None => Ok(()),
            Some((site, point)) => Err(UpstrokeError::EventLog {
                path: self.path.clone(),
                message: format!(
                    "{POISONED_PREFIX}an append returned an error at `Event.{}`'s `{}` point, so \
                     this handle's outcome is unknown and nothing may be appended through it. \
                     Reopen the log through `Event.OpenLog` and establish the stable-prefix \
                     barrier.",
                    site.name(),
                    point.name()
                ),
            }),
        }
    }

    #[must_use]
    pub fn poisoned_at(&self) -> Option<SubEffectPoint> {
        self.poisoned.map(|(_, point)| point)
    }

    #[must_use]
    pub fn poisoned_site(&self) -> Option<EventSite> {
        self.poisoned.map(|(site, _)| site)
    }

    #[must_use]
    pub fn opened_at(&self) -> EventSite {
        self.opened_at
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

pub const POISONED_PREFIX: &str = "the event log handle is poisoned: ";

pub const OPEN_SITES: &[EventSite] = &[EventSite::OpenLog, EventSite::LegacyOpenLog];

pub const TOPOLOGY_APPEND_SITES: &[EventSite] = &[
    EventSite::AppendFirst,
    EventSite::Append,
    EventSite::AppendInformational,
];

#[must_use]
pub fn site_for(body: &TopologyEventBody) -> EventSite {
    if matches!(body, TopologyEventBody::RunStarted { .. }) {
        EventSite::AppendFirst
    } else if body.is_transaction() {
        EventSite::Append
    } else {
        EventSite::AppendInformational
    }
}

/// Refuses a schema-4 `run_started` whose schema the topology reader does not select.
///
/// A log is refused by its reader for this number, so the writer must not commit it: the first
/// line names the schema the whole log is read under, and `select_for_schema` is what the reader
/// asks of it.
fn check_topology_schema(body: &TopologyEventBody) -> Result<(), UpstrokeError> {
    let TopologyEventBody::RunStarted { data } = body else {
        return Ok(());
    };
    let message = match select_for_schema(data.schema, MAX_READABLE_SCHEMA) {
        Ok(ReaderSelection::Topology) => return Ok(()),
        Ok(ReaderSelection::Legacy { schema }) => format!(
            "a schema-4 `run_started` cannot record sequential-run schema {schema}: the topology \
             reader reads only the topology schema, and a sequential run is written through \
             `Event.LegacyAppend`"
        ),
        Err(refusal) => format!(
            "a schema-4 `run_started` recording schema {} was not made a line: {refusal}",
            data.schema
        ),
    };
    Err(UpstrokeError::EventLog {
        path: PathBuf::new(),
        message,
    })
}

/// Refuses a legacy `run_started` or `run_schema_upgraded` that leaves a log no run can be read
/// from.
///
/// Each refusal names the code that would refuse the log, so the writer must not commit it:
///
/// - a `run_started` at schema 0, because run discovery (`header_of` in the run directory's
///   classify module) finds a run only when its log starts at schema 1 or later, so no command
///   would find the run that line begins;
/// - a `run_started` above `LATEST_LEGACY_SCHEMA`, because the legacy reader reads no schema
///   above it;
/// - a `run_schema_upgraded` from schema 0, because no run is ever at schema 0; it is refused
///   before `check_upgrade_transition` is asked;
/// - any other `run_schema_upgraded` that `check_upgrade_transition` refuses, because the legacy
///   reader refuses every log that holds one.
///
/// It looks only at the numbers this one event carries. It does not compare an upgrade's `from`
/// with the schema the log is at, because the handle does not keep that schema; a replay refuses
/// such a log.
fn check_legacy_schema(body: &EventBody, path: &Path) -> Result<(), UpstrokeError> {
    let message = match body {
        EventBody::RunStarted { data } if data.schema == 0 => format!(
            "a legacy `run_started` cannot record schema {}: a run is found only when its log \
             starts at schema 1 or later, so no command would find the run this line begins",
            data.schema
        ),
        EventBody::RunStarted { data } if data.schema > LATEST_LEGACY_SCHEMA => format!(
            "a legacy `run_started` cannot record schema {}: the legacy reader reads no schema \
             above {LATEST_LEGACY_SCHEMA}, and would refuse the log this line begins",
            data.schema
        ),
        EventBody::RunSchemaUpgraded { data } if data.from == 0 => format!(
            "a legacy `run_schema_upgraded` {} -> {} was not written: no run is ever at schema 0, \
             because a run is found only when its log starts at schema 1 or later",
            data.from, data.to
        ),
        EventBody::RunSchemaUpgraded { data } => {
            match check_upgrade_transition(data.from, data.to) {
                Ok(()) => return Ok(()),
                Err(refusal) => format!(
                    "a legacy `run_schema_upgraded` {} -> {} was not written: {refusal}",
                    data.from, data.to
                ),
            }
        }
        _ => return Ok(()),
    };
    Err(UpstrokeError::EventLog {
        path: path.to_path_buf(),
        message,
    })
}

fn wrong_site(
    site: EventSite,
    path: &Path,
    expected: &str,
    allowed: &[EventSite],
) -> UpstrokeError {
    UpstrokeError::EventLog {
        path: path.to_path_buf(),
        message: format!(
            "`Event.{}` is not {expected} ({})",
            site.name(),
            allowed
                .iter()
                .map(|allowed| format!("Event.{}", allowed.name()))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn torn_cut(bytes: &[u8]) -> usize {
    (bytes.len() / 2).max(1).min(bytes.len().saturating_sub(1))
}

fn torn_tail_warning(path: &Path, discarded: usize) -> String {
    format!(
        "{}: discarded {discarded} trailing byte(s) of an event that was never finished being \
         written — the shape an interrupted run leaves behind",
        path.display()
    )
}

fn sync_log_file(
    file: &File,
    path: &Path,
    hooks: &mut dyn EventHooks,
    site: EventSite,
) -> Result<(), UpstrokeError> {
    let io = |source| UpstrokeError::Io {
        path: path.to_path_buf(),
        source,
    };
    crate::util::fsync_file(file).map_err(io)?;
    let len = file.metadata().map_err(io)?.len();
    hooks
        .durability_ledger()
        .record(DurableStep::SyncedFile, path, len);
    hooks.synced(&SyncRecord {
        site,
        point: SubEffectPoint::SyncPrefix,
        target: SyncTarget::LogFile,
        len,
        path: path.to_path_buf(),
    });
    Ok(())
}

fn sync_directory(
    path: &Path,
    hooks: &mut dyn EventHooks,
    site: EventSite,
    point: SubEffectPoint,
) -> Result<(), UpstrokeError> {
    let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    else {
        return Ok(());
    };
    crate::util::fsync_dir(parent).map_err(|source| UpstrokeError::Io {
        path: parent.to_path_buf(),
        source,
    })?;
    let len = std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
    hooks
        .durability_ledger()
        .record(DurableStep::SyncedDirectory, path, len);
    hooks.synced(&SyncRecord {
        site,
        point,
        target: SyncTarget::LogDirectory,
        len,
        path: path.to_path_buf(),
    });
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopologyLine {
    committed: String,
    kind: &'static str,
    site: EventSite,
}

impl TopologyLine {
    /// Builds the committed line for one schema-4 event, and returns the event as that line
    /// reads back.
    ///
    /// # Errors
    ///
    /// Returns `UpstrokeError::EventLog` with an empty path, before anything is serialized,
    /// when a `run_started` records a schema the topology reader does not select: the message
    /// carries `select_for_schema`'s own refusal for a schema this binary does not read, and
    /// names the sequential-run schema for one it reads through the legacy reader. It is also an
    /// `UpstrokeError::EventLog` when the event does not serialize or does not survive its own
    /// wire format.
    pub fn round_trip(event: &TopologyEvent) -> Result<(Self, TopologyEvent), UpstrokeError> {
        check_topology_schema(&event.body)?;
        let kind = event.body.kind();
        let line = serde_json::to_string(event).map_err(|e| UpstrokeError::EventLog {
            path: PathBuf::new(),
            message: format!("serializing {kind}: {e}"),
        })?;
        let written: TopologyEvent =
            serde_json::from_str(&line).map_err(|e| UpstrokeError::EventLog {
                path: PathBuf::new(),
                message: format!(
                    "{kind} does not survive its own wire format ({e}); the log could not be \
                     replayed"
                ),
            })?;
        Ok((
            Self {
                committed: line + "\n",
                kind,
                site: site_for(&event.body),
            },
            written,
        ))
    }

    #[must_use]
    pub fn kind(&self) -> &'static str {
        self.kind
    }

    #[must_use]
    pub fn site(&self) -> EventSite {
        self.site
    }

    #[must_use]
    pub fn committed_bytes(&self) -> &[u8] {
        self.committed.as_bytes()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarrierStep {
    OpenLog,
    SyncPrefix,
    ProvePrefixStable,
    CheckedReplay,
}

impl BarrierStep {
    pub const ALL: &'static [Self] = &[
        Self::OpenLog,
        Self::SyncPrefix,
        Self::ProvePrefixStable,
        Self::CheckedReplay,
    ];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::OpenLog => "Event.OpenLog",
            Self::SyncPrefix => "Event.OpenLog.SyncPrefix",
            Self::ProvePrefixStable => "Event.ProvePrefixStable",
            Self::CheckedReplay => "the checked replay",
        }
    }
}

impl fmt::Display for BarrierStep {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[derive(Debug)]
pub struct BarrierError {
    pub step: BarrierStep,
    pub path: PathBuf,
    pub detail: String,
}

impl fmt::Display for BarrierError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the event log's stable-prefix barrier did not hold at {}: {} ({}). No append handle \
             was handed out and nothing derived from this log was acted on; the run is resumable.",
            self.step,
            self.detail,
            self.path.display()
        )
    }
}

impl std::error::Error for BarrierError {}

impl From<BarrierError> for UpstrokeError {
    fn from(error: BarrierError) -> Self {
        Self::EventLog {
            path: error.path.clone(),
            message: error.to_string(),
        }
    }
}

#[derive(Debug)]
pub struct StablePrefix {
    log: EventLog,
    bytes: Vec<u8>,
    events: Vec<TopologyEvent>,
    fold: TopologyFold,
}

impl StablePrefix {
    #[must_use]
    pub fn log(&mut self) -> &mut EventLog {
        &mut self.log
    }

    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    #[must_use]
    pub fn events(&self) -> &[TopologyEvent] {
        &self.events
    }

    #[must_use]
    pub fn fold(&self) -> &TopologyFold {
        &self.fold
    }

    #[must_use]
    pub fn into_log_and_fold(self) -> (EventLog, Vec<u8>, Vec<TopologyEvent>, TopologyFold) {
        (self.log, self.bytes, self.events, self.fold)
    }
}

#[must_use]
pub fn first_line_digest(bytes: &[u8]) -> Option<String> {
    let end = bytes.iter().position(|byte| *byte == b'\n')?;
    Some(crate::rundir::run_started_sha256(bytes.get(..end)?))
}

fn open_log(options: &OpenOptions, path: &Path) -> std::io::Result<File> {
    options.open(path)
}

/// Reads the opened file from its start, up to the length it has now.
fn read_opened_bounded(file: &mut File) -> std::io::Result<Vec<u8>> {
    let bound = file.metadata()?.len();
    file.seek(SeekFrom::Start(0))?;
    let mut bytes = Vec::new();
    Read::by_ref(file).take(bound).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Says where `found` stops being `expected`, the bytes of the log that `base` names.
fn compare_prefix(found: &[u8], expected: &[u8], base: &str) -> Result<(), String> {
    if found.len() != expected.len() {
        return Err(format!(
            "the reread is {} byte(s) where the {base} was {}",
            found.len(),
            expected.len()
        ));
    }
    match found
        .iter()
        .zip(expected)
        .position(|(found, expected)| found != expected)
    {
        None => Ok(()),
        Some(first) => Err(format!(
            "the reread differs from the {base} at byte {first}"
        )),
    }
}

fn committed_opening_detail(bytes: &[u8], expected: &str) -> Result<(), String> {
    match first_line_digest(bytes) {
        Some(actual) if actual == expected => Ok(()),
        Some(actual) => Err(format!(
            "the committed first line digests {actual}, and the commit record says {expected}"
        )),
        None => Err(format!(
            "the commit record says the first line digests {expected}, and the proven prefix has \
             no committed first line"
        )),
    }
}

pub fn establish_stable_prefix(
    path: &Path,
    inputs: FrozenInputs,
    committed_first_line_sha256: Option<&str>,
    warnings: &mut Vec<String>,
    hooks: &mut dyn EventHooks,
) -> Result<StablePrefix, BarrierError> {
    hooks.phase(EventSite::OpenLog, HookPhase::Before);
    let site = EventSite::OpenLog;
    let recorded = committed_first_line_sha256;
    let (mut log, normalized) = EventLog::open_funnel(
        site, path, recorded, warnings, hooks, open_log,
    )
    .map_err(|(step, error)| BarrierError {
        step,
        path: path.to_path_buf(),
        detail: error.to_string(),
    })?;
    hooks.phase(EventSite::OpenLog, HookPhase::After);

    hooks.phase(EventSite::ProvePrefixStable, HookPhase::Before);
    let unstable = |detail| BarrierError {
        step: BarrierStep::ProvePrefixStable,
        path: path.to_path_buf(),
        detail,
    };
    let prove = |reread: std::io::Result<Vec<u8>>, log: &str| {
        let reread =
            reread.map_err(|source| unstable(format!("{log} could not be reread ({source})")))?;
        if !reread.is_empty() && reread.last() != Some(&b'\n') {
            return Err(unstable(
                "the reread does not end at a commit marker — a torn tail reappeared after the \
                 truncation"
                    .to_owned(),
            ));
        }
        compare_prefix(&reread, &normalized, "prefix synced at open").map_err(unstable)?;
        Ok(reread)
    };
    let reread = match committed_first_line_sha256 {
        None => prove(crate::util::read_file_bounded(path), "the log")?,
        Some(expected) => {
            // The next event goes into the opened file, and a later reader finds the log by its
            // name. So both must hold the bytes that were synced.
            let opened = prove(read_opened_bounded(&mut log.file), "the opened log")?;
            committed_opening_detail(&opened, expected).map_err(unstable)?;
            prove(crate::util::read_file_bounded(path), "the log")?;
            opened
        }
    };
    hooks.phase(EventSite::ProvePrefixStable, HookPhase::After);

    let events = TopologyFold::parse_log(&reread).map_err(|error| BarrierError {
        step: BarrierStep::CheckedReplay,
        path: path.to_path_buf(),
        detail: error.to_string(),
    })?;
    let fold = TopologyFold::replay(inputs, &events).map_err(|error| BarrierError {
        step: BarrierStep::CheckedReplay,
        path: path.to_path_buf(),
        detail: error.to_string(),
    })?;

    Ok(StablePrefix {
        log,
        events,
        bytes: reread,
        fold,
    })
}

pub fn read_all(path: &Path, warnings: &mut Vec<String>) -> Result<Vec<Event>, UpstrokeError> {
    let bytes = read_bytes(path)?;
    let parsed = parse_bytes(path, &bytes)?;
    warnings.extend(parsed.torn_tail_warning);
    Ok(parsed.events)
}

pub(crate) fn read_bytes(path: &Path) -> Result<Vec<u8>, UpstrokeError> {
    match crate::util::read_file_bounded(path) {
        Ok(bytes) => Ok(bytes),
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => {
            Err(UpstrokeError::EventLog {
                path: path.to_path_buf(),
                message: "no event log here — this run never started, or its directory was \
                          removed"
                    .to_owned(),
            })
        }
        Err(source) => Err(UpstrokeError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

pub(crate) struct ParsedLines {
    pub events: Vec<Event>,
    pub torn_tail_warning: Option<String>,
}

pub(crate) fn parse_bytes(path: &Path, bytes: &[u8]) -> Result<ParsedLines, UpstrokeError> {
    let committed_end = bytes
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |position| position + 1);
    let (committed_bytes, trailing) = bytes
        .split_at_checked(committed_end)
        .unwrap_or((bytes, &[]));
    let torn_tail_warning = (!trailing.is_empty()).then(|| {
        format!(
            "{}: dropped an incomplete final line ({} trailing byte(s)) — the shape an \
             interrupted write leaves behind",
            path.display(),
            trailing.len()
        )
    });
    let committed = std::str::from_utf8(committed_bytes).map_err(|error| {
        let line = committed_bytes[..error.valid_up_to()]
            .iter()
            .filter(|byte| **byte == b'\n')
            .count()
            + 1;
        UpstrokeError::EventLog {
            path: path.to_path_buf(),
            message: format!(
                "line {line} contains invalid UTF-8 in a committed event ({error}). This is not a \
                 torn tail — the log has been rewritten, and state derived from what is left \
                 would be confidently wrong."
            ),
        }
    })?;

    let mut events = Vec::with_capacity(committed.lines().count());
    for (position, line) in committed.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let event =
            serde_json::from_str::<Event>(line).map_err(|error| UpstrokeError::EventLog {
                path: path.to_path_buf(),
                message: format!(
                    "line {} is not a valid event ({error}). This is not a torn tail — the log has \
                 been rewritten, and state derived from what is left would be confidently wrong.",
                    position + 1
                ),
            })?;
        events.push(event);
    }
    Ok(ParsedLines {
        events,
        torn_tail_warning,
    })
}

#[derive(Debug)]
pub struct LogTail {
    path: PathBuf,
    offset: u64,
}

impl LogTail {
    #[must_use]
    pub fn new(path: PathBuf) -> Self {
        Self { path, offset: 0 }
    }

    pub fn skip_existing(&mut self) {
        self.offset = std::fs::metadata(&self.path).map_or(0, |meta| meta.len());
    }

    pub fn poll(&mut self, warnings: &mut Vec<String>) -> Result<Vec<Event>, UpstrokeError> {
        let io = |source| UpstrokeError::Io {
            path: self.path.clone(),
            source,
        };
        let Ok(mut file) = File::open(&self.path) else {
            return Ok(Vec::new());
        };
        let length = file.metadata().map_err(io)?.len();
        if length <= self.offset {
            if length < self.offset {
                self.offset = 0;
            }
            if length == self.offset {
                return Ok(Vec::new());
            }
        }
        file.seek(SeekFrom::Start(self.offset)).map_err(io)?;
        let mut buffer = Vec::new();
        file.read_to_end(&mut buffer).map_err(io)?;
        let Some(end) = buffer.iter().rposition(|byte| *byte == b'\n') else {
            return Ok(Vec::new());
        };
        let complete = &buffer[..=end];
        self.offset += complete.len() as u64;
        let parsed = parse_bytes(&self.path, complete)?;
        warnings.extend(parsed.torn_tail_warning);
        Ok(parsed.events)
    }
}

#[cfg(test)]
mod premove;

#[cfg(test)]
mod tests;
