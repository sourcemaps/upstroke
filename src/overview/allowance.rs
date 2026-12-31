//! The allowance half of a snapshot: the pools set up on this machine.

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::io::Read as _;

use super::{
    Allowance, AllowanceGap, Covers, Left, LeftOut, LeftOutReason, Login, Options, Percent, Pool,
    Pools, Source, Timestamp, UnknownReason, Window, WindowPeriod, WindowsFile,
};
use crate::capacity::calibrate::{
    AccountSlot, BP_SCALE, BucketPeriod, BucketScope, BucketStandingSpec, CLOCK_AHEAD_MAX_SECS,
    Calibrator, LedgerView, MAX_SNAPSHOT_BYTES, ModelScope, PollCapture, PoolSpec, PoolWindows,
    PoolWindowsState, SnapshotDefect, WINDOW_FRESH_MAX_AGE_SECS, WindowObservation, WindowState,
    WindowsSnapshot, decode_cli_windows_json,
};
use crate::capacity::machine::GatherOptions;
use crate::capacity::usage::unix_from_rfc3339;
use crate::capacity::{Confidence, Gathered, PoolEstimate, PoolKind, Remaining, Reported};

/// A share this close to a whole basis point counts as that point, because 0.57 times 10,000 comes
/// out as 5,699.999999999999. One operation on a share is off by at most about 1.1e-16, so this
/// covers thousands of them. It is a hundred-millionth of a basis point, so a share that really
/// misses a point by less than that counts as the point too.
const SHARE_TOLERANCE: f64 = 1e-12;

/// Why a saved windows file can't be used. No message names the file, quotes it or carries a
/// source, because any of those can hold a private name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum WindowsFileError {
    /// The file can't be opened or read.
    #[error("the saved windows file can't be read")]
    Unreadable,
    /// The file holds more than 1 MiB.
    #[error("the saved windows file is larger than 1 MiB")]
    TooLarge,
    /// The file isn't a windows document that the capacity engine's reader takes.
    #[error("the saved windows file isn't a document this version can use")]
    NotAWindowsDocument,
    /// The file is a windows document in a format this version doesn't read.
    #[error("the saved windows file is in a format this version doesn't read")]
    UnsupportedFormat,
}

/// What is left in one pool, where that figure comes from and when it was taken.
struct Figure {
    left: Left,
    resets_at: Option<Timestamp>,
    source: Option<Source>,
    measured_at: Option<Timestamp>,
    received_at: Option<Timestamp>,
}

impl Figure {
    fn bare(left: Left) -> Self {
        Self {
            left,
            resets_at: None,
            source: None,
            measured_at: None,
            received_at: None,
        }
    }
}

/// A reading of the saved windows document that the capacity engine accepted, with the share it
/// says is used in basis points.
struct Reading {
    window: Window,
    used_bp: u32,
}

/// The saved windows document `path` names, read once and within the bound, or `None` when no
/// file is named.
pub(super) fn read_windows_file(
    path: Option<&std::path::Path>,
) -> Result<Option<WindowsSnapshot>, WindowsFileError> {
    let Some(path) = path else {
        return Ok(None);
    };
    let bytes = read_bounded(path, MAX_SNAPSHOT_BYTES)?;
    let text = as_utf8(&bytes)?;
    decode_cli_windows_json(&text).map(Some).map_err(refusal)
}

/// The allowance half of the snapshot at `now`, and how many warnings it leaves out.
pub(super) fn read(
    options: &Options,
    document: Option<&WindowsSnapshot>,
    now: u64,
) -> (Allowance, usize) {
    let mut warnings = Vec::new();
    let loaded = crate::config::load_for_report(
        None,
        &options.repo_root,
        options.pools_path.as_deref(),
        &mut warnings,
    );
    // Only the count is kept, because a refusal's text and a warning's can name paths and pools.
    let Ok(config) = loaded else {
        let refused = Allowance::NotAvailable {
            reason: AllowanceGap::SettingsRefused,
        };
        return (refused, warnings.len());
    };
    let gathered = crate::capacity::machine::gather(
        &GatherOptions {
            scope: config.capacity_scope,
            repo_root: &options.repo_root,
            machine_dir: config.machine_dir.as_deref(),
            pools: &config.pools,
            now_unix: now,
        },
        &mut warnings,
    );
    let pools = Pools {
        pools: shown(&config.pools, &gathered, document, options.names, now),
        windows_file: document.map(|saved| saved_file(saved, &config.pools)),
    };
    (Allowance::Read(pools), warnings.len())
}

/// At most `limit` bytes of the file at `path` and one more, read once from a single open. The
/// kind of file isn't asked, so that a pipe works and nothing can change between a look and the
/// open.
fn read_bounded(path: &std::path::Path, limit: usize) -> Result<Vec<u8>, WindowsFileError> {
    let Ok(file) = std::fs::File::open(path) else {
        return Err(WindowsFileError::Unreadable);
    };
    let mut bytes = Vec::new();
    let bound = u64::try_from(limit).unwrap_or(u64::MAX).saturating_add(1);
    if file.take(bound).read_to_end(&mut bytes).is_err() {
        return Err(WindowsFileError::Unreadable);
    }
    if bytes.len() > limit {
        return Err(WindowsFileError::TooLarge);
    }
    Ok(bytes)
}

/// The file's bytes as UTF-8: without a UTF-8 mark, or turned from UTF-16 with a mark in either
/// byte order, which is what a Windows shell's `>` writes.
fn as_utf8(bytes: &[u8]) -> Result<Cow<'_, [u8]>, WindowsFileError> {
    match bytes {
        [0xEF, 0xBB, 0xBF, rest @ ..] => Ok(Cow::Borrowed(rest)),
        [0xFF, 0xFE, rest @ ..] => utf16(rest, u16::from_le_bytes).map(Cow::Owned),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, u16::from_be_bytes).map(Cow::Owned),
        plain => Ok(Cow::Borrowed(plain)),
    }
}

/// UTF-16 in the byte order `unit` reads, as UTF-8. An odd length or a broken surrogate isn't a
/// windows document.
fn utf16(bytes: &[u8], unit: fn([u8; 2]) -> u16) -> Result<Vec<u8>, WindowsFileError> {
    let pairs = bytes.chunks_exact(2);
    if !pairs.remainder().is_empty() {
        return Err(WindowsFileError::NotAWindowsDocument);
    }
    let units: Result<Vec<u16>, _> = pairs
        .map(|pair| <[u8; 2]>::try_from(pair).map(unit))
        .collect();
    match units.ok().and_then(|all| String::from_utf16(&all).ok()) {
        Some(text) => Ok(text.into_bytes()),
        None => Err(WindowsFileError::NotAWindowsDocument),
    }
}

fn refusal(defect: SnapshotDefect) -> WindowsFileError {
    match defect {
        SnapshotDefect::TooLarge => WindowsFileError::TooLarge,
        SnapshotDefect::UnsupportedSchema { .. }
        | SnapshotDefect::UnsupportedCalculation { .. } => WindowsFileError::UnsupportedFormat,
        SnapshotDefect::Malformed
        | SnapshotDefect::TooManyBuckets
        | SnapshotDefect::TooManyAccounts => WindowsFileError::NotAWindowsDocument,
    }
}

/// How many of the saved document's entries belong to no pool set up here.
fn saved_file(document: &WindowsSnapshot, configured: &[crate::capacity::Pool]) -> WindowsFile {
    let specs: Vec<PoolSpec> = configured.iter().map(pool_spec).collect();
    let unmatched_pools = document
        .pools
        .iter()
        .filter(|entry| !specs.iter().any(|spec| names_pool(entry, spec)))
        .count();
    WindowsFile {
        login: Login::AssumedSame,
        unmatched_pools,
    }
}

/// Whether an entry of the saved document names the pool: the same name and agent. An entry that
/// was read also needs a pool metered by windows and that pool's account kind. One that wasn't read
/// doesn't, because the document has an entry for every pool that was set up, whatever meters it.
fn names_pool(entry: &PoolWindows, spec: &PoolSpec) -> bool {
    let same_account = match entry.state {
        PoolWindowsState::Read => {
            spec.kind == PoolKind::SubscriptionWindow && entry.account == Some(spec.account_kind())
        }
        PoolWindowsState::Unavailable | PoolWindowsState::NotAsked => true,
    };
    entry.pool == spec.name && entry.agent == spec.agent && same_account
}

/// Whether an entry of the saved document says something about what is left in the pool.
fn belongs(entry: &PoolWindows, spec: &PoolSpec) -> bool {
    spec.kind == PoolKind::SubscriptionWindow && names_pool(entry, spec)
}

fn shown(
    configured: &[crate::capacity::Pool],
    gathered: &Gathered,
    document: Option<&WindowsSnapshot>,
    names: bool,
    now: u64,
) -> Vec<Pool> {
    let estimates = crate::capacity::estimate_gathered(configured, gathered);
    let mut specs: Vec<PoolSpec> = configured.iter().map(pool_spec).collect();
    let limits = recorded_limits(&specs, &gathered.observations.exhausted);
    for spec in &mut specs {
        spec.held = limits.contains_key(&spec.account_slot());
    }
    let accepted = accepted_readings(document, &specs, now);
    let mut pools: Vec<Pool> = Vec::with_capacity(configured.len());
    let mut accounts: Vec<AccountSlot> = Vec::with_capacity(configured.len());
    let listed = configured.iter().zip(&estimates).zip(&specs).zip(accepted);
    for (((pool, estimate), spec), readings) in listed {
        let agent = crate::agent::by_id(&pool.agent).map(|adapter| adapter.id());
        let account = spec.account_slot();
        let number = 1 + pools.iter().filter(|other| other.agent == agent).count();
        let same_account_as = pools
            .iter()
            .zip(&accounts)
            .find(|(other, slot)| other.agent == agent && **slot == account)
            .map(|(first, _)| first.number);
        let left_out = left_out_of(document, spec, &readings, now);
        let figure = match limits.get(&account) {
            Some(resets) => recorded_limit(resets, now),
            None => estimated(pool, spec, estimate, gathered, &readings, &left_out, now),
        };
        let windows = readings.into_iter().map(|each| each.window).collect();
        pools.push(Pool {
            agent,
            number,
            name: names.then(|| pool.name.clone()),
            kind: pool.kind,
            same_account_as,
            reserve_percent: Percent::rounded_up(spec.reserve_bp),
            safety_margin_percent: Percent::rounded_up(kept_basis_points(pool.safety_margin)),
            left: figure.left,
            resets_at: figure.resets_at,
            source: figure.source,
            measured_at: figure.measured_at,
            received_at: figure.received_at,
            windows,
            left_out,
        });
        accounts.push(account);
    }
    pools
}

/// The readings of the saved document that the capacity engine accepts at `now`, one list for
/// each of `specs` in its order. Which reading counts is the engine's decision alone.
fn accepted_readings(
    document: Option<&WindowsSnapshot>,
    specs: &[PoolSpec],
    now: u64,
) -> Vec<Vec<Reading>> {
    let capture = PollCapture {
        windows: document.map(|saved| received_in_time(saved, now)),
    };
    // A new calibrator with an empty ledger has no history, so only this document counts.
    let mut calibrator = Calibrator::new();
    let ledger = LedgerView::default();
    let outcome = calibrator.ingest_poll(&capture, &ledger, specs, now);
    outcome
        .standings
        .iter()
        .map(|standing| readings_of(standing.pool.kind, &standing.buckets))
        .collect()
}

/// The document without its entries received more than `CLOCK_AHEAD_MAX_SECS` ahead of `now`.
fn received_in_time(document: &WindowsSnapshot, now: u64) -> WindowsSnapshot {
    // The engine holds a measurement time to the clock but not a time of receipt, so an entry
    // received too far ahead would count whenever its measurement time is in time.
    let latest = now.saturating_add(CLOCK_AHEAD_MAX_SECS);
    let mut kept = document.clone();
    kept.pools.retain(|entry| received_by(entry, latest));
    kept
}

fn received_by(entry: &PoolWindows, latest: u64) -> bool {
    entry.received_at.is_none_or(|at| at <= latest)
}

/// The windows the engine accepted for a pool metered by windows. Any other pool gets none: the
/// engine makes its budget standing from the pool's own settings, not from the document.
fn readings_of(kind: PoolKind, buckets: &[BucketStandingSpec]) -> Vec<Reading> {
    if kind == PoolKind::SubscriptionWindow {
        buckets.iter().filter_map(reading_of).collect()
    } else {
        Vec::new()
    }
}

/// The bucket's accepted reading as a window, `None` without one and for a month or a budget.
fn reading_of(bucket: &BucketStandingSpec) -> Option<Reading> {
    let reading = bucket.reading?;
    let (window, covers) = labels(bucket.period, bucket.scope)?;
    // The engine observes at the time of receipt when the document gave no measurement time, and
    // that time isn't a measurement.
    let observed = Timestamp::from_unix(reading.obs_time);
    let measured_at = reading.as_of_present.then_some(observed);
    Some(Reading {
        window: Window {
            window,
            covers,
            used_percent: Percent::rounded_up(reading.used_bp),
            resets_at: reading.resets_at.map(Timestamp::from_unix),
            measured_at,
            received_at: Timestamp::from_unix(reading.received_at),
        },
        used_bp: reading.used_bp,
    })
}

/// How long a bucket's window lasts and what use it counts, `None` for a month or a budget, which
/// are no windows of the document.
fn labels(period: BucketPeriod, scope: BucketScope) -> Option<(WindowPeriod, Covers)> {
    let window = match period {
        BucketPeriod::FiveHour => WindowPeriod::FiveHour,
        BucketPeriod::Week => WindowPeriod::Week,
        BucketPeriod::Month => return None,
    };
    let covers = match scope {
        BucketScope::All => Covers::Account,
        BucketScope::Gemini => Covers::GeminiModels,
        BucketScope::Model(ModelScope::Opus) => Covers::OpusModels,
        BucketScope::Model(ModelScope::Sonnet) => Covers::SonnetModels,
        BucketScope::Model(ModelScope::Haiku) => Covers::HaikuModels,
        BucketScope::Model(ModelScope::Fable) => Covers::FableModels,
        BucketScope::Model(ModelScope::ThirdParty) => Covers::ThirdPartyModels,
        BucketScope::Budget => return None,
    };
    Some((window, covers))
}

/// The readings of the document's entries for the pool that don't count, in the document's order.
fn left_out_of(
    document: Option<&WindowsSnapshot>,
    spec: &PoolSpec,
    accepted: &[Reading],
    now: u64,
) -> Vec<LeftOut> {
    let entries = document.into_iter().flat_map(|saved| &saved.pools);
    entries
        .filter(|entry| belongs(entry, spec))
        .flat_map(|entry| entry_left_out(entry, accepted, now))
        .collect()
}

/// What one entry leaves out: the whole entry when it wasn't read, else those of its windows that
/// don't count.
fn entry_left_out(entry: &PoolWindows, accepted: &[Reading], now: u64) -> Vec<LeftOut> {
    match entry.state {
        PoolWindowsState::Read => entry
            .windows
            .iter()
            .filter_map(|window| window_left_out(entry, window, accepted, now))
            .collect(),
        // The entry's own reason is free text from the document, so it isn't copied.
        PoolWindowsState::Unavailable | PoolWindowsState::NotAsked => vec![LeftOut {
            window: None,
            covers: None,
            reason: LeftOutReason::PoolNotRead,
        }],
    }
}

/// Why one window of a read entry doesn't count, or `None`: when the provider has no such window,
/// and when the pool shows an accepted reading for the same period and models, which another
/// entry on the same account can bring when it is newer than this one.
fn window_left_out(
    entry: &PoolWindows,
    window: &WindowObservation,
    accepted: &[Reading],
    now: u64,
) -> Option<LeftOut> {
    let (period, covers) = labels(window.period, window.scope)?;
    let shown = accepted
        .iter()
        .any(|each| each.window.window == period && each.window.covers == covers);
    if shown {
        return None;
    }
    let reason = match window.state {
        WindowState::Absent => return None,
        WindowState::Unreadable => LeftOutReason::WindowNotRead,
        WindowState::Read => not_counted(entry, window.resets_at, now),
    };
    Some(LeftOut {
        window: Some(period),
        covers: Some(covers),
        reason,
    })
}

/// The first reason that fits a reading the engine didn't accept. These words only explain what
/// the engine decided: they never decide whether a reading counts.
fn not_counted(entry: &PoolWindows, resets_at: Option<u64>, now: u64) -> LeftOutReason {
    let Some(observed) = entry.as_of.or(entry.received_at) else {
        return LeftOutReason::ReadingNotUsable;
    };
    let latest = now.saturating_add(CLOCK_AHEAD_MAX_SECS);
    let ahead = [entry.as_of, entry.received_at]
        .into_iter()
        .flatten()
        .any(|time| time > latest);
    if ahead {
        LeftOutReason::ReadingFromTheFuture
    } else if now.saturating_sub(observed) > WINDOW_FRESH_MAX_AGE_SECS {
        LeftOutReason::ReadingTooOld
    } else if resets_at.is_some_and(|reset| reset <= now.max(observed)) {
        LeftOutReason::WindowResetPassed
    } else {
        // What remains is a measurement time more than CLOCK_AHEAD_MAX_SECS after the time of
        // receipt: the engine refuses it, and the decoder lets it through.
        LeftOutReason::ReadingNotUsable
    }
}

/// The resets recorded for each account that a recorded limit holds, whichever of the account's
/// pools the limit names.
fn recorded_limits<'a>(
    specs: &[PoolSpec],
    exhausted: &'a BTreeMap<String, Option<String>>,
) -> BTreeMap<AccountSlot, Vec<Option<&'a str>>> {
    let mut limits: BTreeMap<AccountSlot, Vec<Option<&'a str>>> = BTreeMap::new();
    for spec in specs {
        if let Some(reset) = exhausted.get(&spec.name) {
            limits
                .entry(spec.account_slot())
                .or_default()
                .push(reset.as_deref());
        }
    }
    limits
}

/// A limit recorded on the pool's account, which nothing overrides: used up while the latest of
/// its resets that can be read is ahead, unknown once that has passed or when none can be read.
fn recorded_limit(resets: &[Option<&str>], now: u64) -> Figure {
    let latest = resets
        .iter()
        .copied()
        .flatten()
        .filter_map(unix_from_rfc3339)
        .max();
    let left = match latest {
        Some(reset) if reset > now => Left::UsedUp,
        Some(_) => unknown(UnknownReason::LimitResetPassed),
        None => unknown(UnknownReason::LimitWithoutReset),
    };
    // The record doesn't keep when the limit was recorded, so neither time is given.
    Figure {
        resets_at: latest.map(Timestamp::from_unix),
        source: Some(Source::RunLog),
        ..Figure::bare(left)
    }
}

/// What a pool that no recorded limit holds shows: the lower of the estimate and what the readings
/// for the whole account leave, compared in basis points, and the readings' figure on a tie.
fn estimated(
    pool: &crate::capacity::Pool,
    spec: &PoolSpec,
    estimate: &PoolEstimate,
    gathered: &Gathered,
    readings: &[Reading],
    left_out: &[LeftOut],
    now: u64,
) -> Figure {
    if !pool.usable {
        return agent_not_known();
    }
    let measured = account_reading(readings, spec.reserve_bp);
    match estimate.remaining {
        Remaining::AtMost(share) => {
            let basis_points = left_basis_points(share);
            if let Some((_, figure)) = measured.filter(|(left, _)| *left <= basis_points) {
                return figure;
            }
            let reported = gathered.reported.get(&pool.name);
            let reported = reported.filter(|_| estimate.confidence == Confidence::Reported);
            at_most(basis_points, reported, now)
        }
        // A reading is a limit, and so it is lower than no limit.
        Remaining::Unmetered => measured.map_or_else(no_limit, |(_, figure)| figure),
        // A limit the estimate sees is a recorded one, and that holds the pool before this.
        Remaining::Exhausted | Remaining::Unknown => match measured {
            Some((_, figure)) => figure,
            None => unmeasured(pool, readings, left_out),
        },
    }
}

/// What the readings for the whole account leave after the pool's reserve, in basis points, with
/// the figure of the reading that leaves the least. The safety margin isn't taken off, because a
/// fresh reading is a measurement and not an estimate.
fn account_reading(readings: &[Reading], reserve_bp: u32) -> Option<(u32, Figure)> {
    let (basis_points, reading) = readings
        .iter()
        .filter(|each| each.window.covers == Covers::Account)
        .map(|each| (left_after(each.used_bp, reserve_bp), each))
        .min_by_key(|(basis_points, _)| *basis_points)?;
    let window = &reading.window;
    let figure = Figure {
        left: Left::AtMost {
            percent: Percent::rounded_down(basis_points),
        },
        resets_at: window.resets_at,
        source: Some(Source::WindowsFile),
        measured_at: window.measured_at,
        received_at: Some(window.received_at),
    };
    Some((basis_points, figure))
}

fn left_after(used_bp: u32, reserve_bp: u32) -> u32 {
    BP_SCALE.saturating_sub(used_bp).saturating_sub(reserve_bp)
}

/// A pool whose agent this version can't use.
fn agent_not_known() -> Figure {
    Figure::bare(unknown(UnknownReason::AgentNotKnown))
}

/// A pool with no limit.
fn no_limit() -> Figure {
    Figure::bare(Left::NoLimit)
}

/// An upper bound on what is left: from the provider's report when the estimate took it, else
/// from this machine's own recorded spend, which is measured as the snapshot is taken.
fn at_most(basis_points: u32, reported: Option<&Reported>, now: u64) -> Figure {
    let left = Left::AtMost {
        percent: Percent::rounded_down(basis_points),
    };
    let Some(report) = reported else {
        return Figure {
            source: Some(Source::OwnSpend),
            measured_at: Some(Timestamp::from_unix(now)),
            ..Figure::bare(left)
        };
    };
    let fetched_at = timestamp(&report.fetched_at);
    Figure {
        resets_at: report.resets_at.as_deref().and_then(timestamp),
        source: Some(Source::ProviderReport),
        measured_at: fetched_at,
        received_at: fetched_at,
        ..Figure::bare(left)
    }
}

/// A pool that nothing gives a figure for. The first left-out reading for the whole account, or
/// of an entry that wasn't read, says why. Accepted readings without a figure are for some of its
/// models only, because a reading for the whole account always gives one.
fn unmeasured(pool: &crate::capacity::Pool, readings: &[Reading], left_out: &[LeftOut]) -> Figure {
    let whole_account = left_out
        .iter()
        .find(|each| each.covers.is_none_or(|it| it == Covers::Account));
    let reason = if let Some(first) = whole_account {
        UnknownReason::LeftOut(first.reason)
    } else if !readings.is_empty() {
        UnknownReason::OnlyModelsMeasured
    } else if pool.usage.is_some() {
        UnknownReason::NoUsableReport
    } else {
        UnknownReason::NotMeasured
    };
    Figure::bare(unknown(reason))
}

fn unknown(reason: UnknownReason) -> Left {
    Left::Unknown { reason }
}

fn timestamp(text: &str) -> Option<Timestamp> {
    unix_from_rfc3339(text).map(Timestamp::from_unix)
}

fn pool_spec(pool: &crate::capacity::Pool) -> PoolSpec {
    PoolSpec {
        name: pool.name.clone(),
        agent: pool.agent.clone(),
        kind: pool.kind,
        profile: pool.profile.clone(),
        reserve_bp: kept_basis_points(pool.reserve),
        monthly_allowance_micros: None,
        monthly_spent_micros: None,
        usable: pool.usable,
        held: false,
    }
}

fn kept_basis_points(share: f64) -> u32 {
    if share.is_finite() {
        // Clamping before scaling bounds the value by BP_SCALE, so the cast loses nothing.
        ((share - SHARE_TOLERANCE).clamp(0.0, 1.0) * f64::from(BP_SCALE)).ceil() as u32
    } else {
        BP_SCALE
    }
}

fn left_basis_points(share: f64) -> u32 {
    if share.is_finite() {
        // Clamping before scaling bounds the value by BP_SCALE, so the cast loses nothing.
        ((share + SHARE_TOLERANCE).clamp(0.0, 1.0) * f64::from(BP_SCALE)).floor() as u32
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Duration;

    use super::*;
    use crate::events::{AttemptRecord, Event, EventBody, PoolExhausted, RunStarted};
    use crate::overview::{Grants, GrantsGap, Queue, QueueGap, Snapshot, take_at};
    use crate::util::rfc3339_utc;
    use crate::workspace_manager::fixture::{create_dir, scratch, write_file};

    const NOW: u64 = 1_797_948_191;

    const DEC_22: u64 = 1_797_897_600;

    const STAMPED: &str = "2026-12-22T06:00:00Z";

    const RUN: &str = "01KXB3M9Q2T7V5W8Y1Z4C6D0EF";

    const WINDOW: &str = "subscription-window";

    const WORK: &str = "profile = \"work\"\n";

    const TWO_AGENTS_NAMES: [&str; 7] = [
        "home",
        "team",
        "office",
        "office-alias",
        "solo",
        "home-alias",
        "team-alias",
    ];

    const ALIAS_LINES: [&str; 2] = [
        "  claude-code pool 3 (same account as claude-code pool 2): unknown",
        "  codex pool 3 (same account as codex pool 1): unknown",
    ];

    const ASKED: &str = "2026-12-22T14:00:00Z";

    const MARKER: &str = "quokkamarker";

    const UTF8_MARK: [u8; 3] = [0xEF, 0xBB, 0xBF];

    const MESSAGES: [(WindowsFileError, &str); 4] = [
        (
            WindowsFileError::Unreadable,
            "the saved windows file can't be read",
        ),
        (
            WindowsFileError::TooLarge,
            "the saved windows file is larger than 1 MiB",
        ),
        (
            WindowsFileError::NotAWindowsDocument,
            "the saved windows file isn't a document this version can use",
        ),
        (
            WindowsFileError::UnsupportedFormat,
            "the saved windows file is in a format this version doesn't read",
        ),
    ];

    const MEASURED: u64 = NOW - 120;

    const RECEIVED: u64 = NOW - 60;

    const FRESH: (Option<u64>, u64) = (Some(MEASURED), RECEIVED);

    const SOON: u64 = NOW + 3 * 3_600;

    const LATER: u64 = NOW + 3 * 86_400;

    const FIVE_HOUR: WindowPeriod = WindowPeriod::FiveHour;

    const WEEK: WindowPeriod = WindowPeriod::Week;

    const ACCOUNT: Covers = Covers::Account;

    const LAB: &str = "profile = \"lab\"\n";

    const SOLO: &str = "profile = \"solo\"\n";

    const REPORTED: &str = concat!(
        "profile = \"spare\"\n",
        "usage_provider = \"anthropic-cost\"\n",
        "usage_token_env = \"UPSTROKE_TEST_KEY\"\n",
    );

    const EXHAUSTED: &str = "Exhaustion recorded. Current allowance unknown.";

    const NEW_YEAR: u64 = DEC_22 + 10 * 86_400;

    const MIB: usize = 1_048_576;

    const POOL_MARKERS: [&str; 2] = ["aardvarkmarker", "bandicootmarker"];

    const UNKNOWN_AGENTS: [&str; 2] = ["emumarker", "potoroomarker"];

    const OTHER_MARKERS: [&str; 18] = [
        "owletmarker",
        "bilbymarker",
        "cassowarymarker",
        "DINGOMARKER",
        "echidnamarker",
        "galahmarker",
        "ibismarker",
        "jabirumarker",
        "kookaburramarker",
        "lyrebirdmarker",
        "magpiemarker",
        "mopokemarker",
        "nightjarmarker",
        "jerboamarker",
        MARKER,
        "koalamarker",
        "numbatmarker",
        "wallabymarker",
    ];

    const MARKED_KEYS: &str = concat!(
        "profile = \"bilbymarker\"\n",
        "endpoint = \"https://cassowarymarker.example/usage\"\n",
        "usage_provider = \"anthropic-cost\"\n",
        "usage_token_env = \"DINGOMARKER\"\n",
        "usage_account = \"echidnamarker\"\n",
    );

    #[cfg(unix)]
    const TRAPPED_AGENTS: [&str; 4] = ["claude-code", "copilot", "codex", "antigravity"];

    #[cfg(unix)]
    const TRAPPED_PROGRAMS: [&str; 6] = ["claude", "copilot", "codex", "agy", "git", "curl"];

    #[cfg(unix)]
    const SNAPSHOT_CHILD: &str =
        "overview::allowance::tests::snapshot_under_trapped_programs_child";

    #[cfg(unix)]
    const REPORT_CHILD: &str = "overview::allowance::tests::report_under_trapped_programs_child";

    #[test]
    fn a_pools_file_with_no_pools_is_read_as_none_and_the_text_says_none_are_set_up() {
        let tree = scratch("overview-no-pools");
        let snapshot = taken(&options_with(tree.path(), ""));
        assert_eq!(snapshot, expected(read_of(Vec::new()), 0, false));
        let text = snapshot.to_text();
        assert!(text.contains("\n  No pools are set up.\n"), "{text}");
    }

    #[test]
    fn a_bad_capacity_table_in_the_repository_settings_refuses_the_pools_and_keeps_the_rest() {
        let tree = scratch("overview-bad-capacity");
        let root = tree.path();
        let settings = root.join("upstroke.toml");
        write_file(&settings, b"[capacity]\nscope = \"galaxy\"\n");
        let pools = table("home", "claude-code", WINDOW, "");
        let snapshot = taken(&options_with(root, &pools));
        let refused = Allowance::NotAvailable {
            reason: AllowanceGap::SettingsRefused,
        };
        assert_eq!(snapshot, expected(refused, 0, false));
        let (json, text) = forms(&snapshot);
        let gap = "\n  Not shown: the settings can't be used.";
        assert!(text.contains(gap), "{text}");
        assert!(json.contains("\"settings-refused\""), "{json}");
        for form in [json, text] {
            assert!(!form.contains("galaxy"), "{form}");
        }
    }

    #[test]
    fn each_agent_numbers_its_pools_and_an_alias_names_the_first_pool_on_its_account() {
        let tree = scratch("overview-aliases");
        let snapshot = taken(&two_agents(tree.path()));
        assert_eq!(snapshot, expected(read_of(two_agents_pools()), 0, false));
        let text = snapshot.to_text();
        for line in ALIAS_LINES {
            assert!(text.contains(line), "{line} in {text}");
        }
    }

    #[test]
    fn with_names_asked_for_each_pool_also_carries_its_configured_name() {
        let tree = scratch("overview-pool-names");
        let options = Options {
            names: true,
            ..two_agents(tree.path())
        };
        let snapshot = taken(&options);
        let pools: Vec<Pool> = two_agents_pools()
            .into_iter()
            .zip(TWO_AGENTS_NAMES)
            .map(|(pool, name)| with_name(name, pool))
            .collect();
        assert_eq!(snapshot, expected(read_of(pools), 0, true));
        let text = snapshot.to_text();
        let line = "  claude-code pool 3 \"office-alias\" (same account as claude-code pool 2)";
        assert!(text.contains(line), "{text}");
    }

    #[test]
    fn pools_whose_agent_this_version_does_not_know_have_no_agent_and_share_one_count() {
        let tree = scratch("overview-unknown-agent");
        let pools = [
            table("local", "aider", "unmetered", ""),
            table("home", "claude-code", WINDOW, ""),
            table("spare", "wibble", "credits", ""),
            table("local-alias", "aider", "unmetered", ""),
        ]
        .concat();
        let options = options_with(tree.path(), &pools);
        let snapshot = taken(&options);
        let (unmetered, claude) = (PoolKind::Unmetered, Some("claude-code"));
        let read = read_of(vec![
            unusable(1, unmetered),
            unmeasured(claude, 1, PoolKind::SubscriptionWindow),
            unusable(2, PoolKind::Credits),
            alias(1, unusable(3, unmetered)),
        ]);
        assert_eq!(snapshot, expected(read, 3, false));
        let names_shown = Options {
            names: true,
            ..options
        };
        let (json, text) = forms(&snapshot);
        let line = "\n  another agent, pool 2: unknown: this version can't use its agent\n";
        assert!(text.contains(line), "{text}");
        let (named_json, named_text) = forms(&taken(&names_shown));
        for form in [json, text, named_json, named_text] {
            for word in ["aider", "wibble"] {
                assert!(!form.contains(word), "{word} in {form}");
            }
        }
    }

    #[test]
    fn a_reserve_and_a_safety_margin_are_rounded_up_and_a_share_that_is_not_finite_is_whole() {
        let tree = scratch("overview-shares");
        let pools = [
            table("plain", "codex", WINDOW, ""),
            table("odd", "codex", WINDOW, &shares("0.101", "0.149")),
            table("float", "codex", WINDOW, &shares("0.07", "0.0001")),
            table("ends", "codex", WINDOW, &shares("0.0", "1.0")),
            table("over", "codex", WINDOW, &shares("0.20004", "0.15004")),
        ]
        .concat();
        let options = options_with(tree.path(), &pools);
        let snapshot = taken(&options);
        let percents: Vec<(u8, u8)> = pools_of(&snapshot).iter().map(shares_of).collect();
        assert_eq!(percents, [(20, 15), (11, 15), (7, 1), (0, 100), (21, 16)]);

        let mut warnings = Vec::new();
        let pools_path = options.pools_path.as_deref();
        let loaded = crate::config::load_for_report(None, tree.path(), pools_path, &mut warnings);
        let mut configured = loaded.expect("the pools file loads").pools;
        let (up, down) = (f64::INFINITY, f64::NEG_INFINITY);
        let odd = [f64::NAN, up, down, f64::NAN, up];
        for (pool, share) in configured.iter_mut().zip(odd) {
            pool.reserve = share;
            pool.safety_margin = share;
        }
        let kept = shown(&configured, &Gathered::default(), None, false, NOW);
        let whole: Vec<(u8, u8)> = kept.iter().map(shares_of).collect();
        assert_eq!(whole, [(100, 100); 5]);
    }

    #[test]
    fn a_warning_is_counted_and_its_text_is_in_neither_form() {
        let tree = scratch("overview-warning");
        let pools = table("quiet", "codex", WINDOW, "wombatmarker = 1\n");
        let snapshot = taken(&options_with(tree.path(), &pools));
        let codex = unmeasured(Some("codex"), 1, PoolKind::SubscriptionWindow);
        assert_eq!(snapshot, expected(read_of(vec![codex]), 1, false));
        let (json, text) = forms(&snapshot);
        let counted = "\n  1 warning about your settings and usage records.";
        assert!(text.contains(counted), "{text}");
        let folder = tree.path().display().to_string();
        for form in [json, text] {
            for word in ["wombatmarker", "quiet", "pools.toml", folder.as_str()] {
                assert!(!form.contains(word), "{word} in {form}");
            }
        }
    }

    #[test]
    fn an_unmetered_pool_has_no_limit_and_no_source() {
        let tree = scratch("overview-unmetered");
        let pools = table("local", "claude-code", "unmetered", "");
        let snapshot = taken(&options_with(tree.path(), &pools));
        let local = Pool {
            left: Left::NoLimit,
            ..unmeasured(Some("claude-code"), 1, PoolKind::Unmetered)
        };
        assert_eq!(snapshot, expected(read_of(vec![local]), 0, false));
        let text = snapshot.to_text();
        let line = "\n  claude-code pool 1: no limit\n";
        assert!(text.contains(line), "{text}");
    }

    #[test]
    fn recorded_spend_under_a_monthly_allowance_is_an_upper_bound_measured_now() {
        let tree = scratch("overview-own-spend");
        let root = tree.path();
        run_log(root, vec![spent("api", 10.0)]);
        let pools = table("api", "codex", "api-key", "monthly_allowance = 40\n");
        let snapshot = taken(&options_with(root, &pools));
        // $10 of $40 leaves 0.75 of it, 0.6375 after the 15% margin and 0.4375 after the reserve.
        let api = Pool {
            left: Left::AtMost {
                percent: Percent::rounded_down(4_375),
            },
            source: Some(Source::OwnSpend),
            measured_at: Some(Timestamp::from_unix(NOW)),
            ..unmeasured(Some("codex"), 1, PoolKind::ApiKey)
        };
        assert_eq!(snapshot, expected(read_of(vec![api]), 0, false));
        let text = snapshot.to_text();
        let line = "\n  codex pool 1: at most 43% left, from this month's recorded spend\n";
        assert!(text.contains(line), "{text}");
    }

    #[test]
    fn a_recorded_limit_with_its_reset_ahead_uses_up_every_pool_on_that_account() {
        let tree = scratch("overview-limit-ahead");
        let root = tree.path();
        let recorded = limit("home", "claude-code", "2026-12-22T17:00:00Z");
        run_log(root, vec![recorded]);
        let pools = [
            table("home", "claude-code", WINDOW, ""),
            table("office", "claude-code", WINDOW, WORK),
            table("home-alias", "claude-code", WINDOW, ""),
        ]
        .concat();
        let snapshot = taken(&options_with(root, &pools));
        let (claude, window) = (Some("claude-code"), PoolKind::SubscriptionWindow);
        let used_up = |pool: Pool| Pool {
            left: Left::UsedUp,
            resets_at: Some(Timestamp::from_unix(DEC_22 + 17 * 3_600)),
            source: Some(Source::RunLog),
            ..pool
        };
        let read = read_of(vec![
            used_up(unmeasured(claude, 1, window)),
            unmeasured(claude, 2, window),
            used_up(alias(1, unmeasured(claude, 3, window))),
        ]);
        assert_eq!(snapshot, expected(read, 0, false));
        let text = snapshot.to_text();
        for line in [
            "\n  claude-code pool 1: used up until 2026-12-22 17:00:00 UTC\n",
            "\n  claude-code pool 2: unknown: nothing has measured it\n",
            " (same account as claude-code pool 1): used up until 2026-12-22 17:00:00 UTC\n",
        ] {
            assert!(text.contains(line), "{line} in {text}");
        }
    }

    #[test]
    fn a_recorded_limit_whose_reset_has_passed_leaves_the_pool_unknown_with_that_reset() {
        let tree = scratch("overview-limit-passed");
        let root = tree.path();
        run_log(root, vec![limit("spare", "codex", "2026-12-22T09:00:00Z")]);
        let snapshot = taken(&options_with(root, &table("spare", "codex", WINDOW, "")));
        let spare = Pool {
            left: unknown(UnknownReason::LimitResetPassed),
            resets_at: Some(Timestamp::from_unix(DEC_22 + 9 * 3_600)),
            source: Some(Source::RunLog),
            ..unmeasured(Some("codex"), 1, PoolKind::SubscriptionWindow)
        };
        assert_eq!(snapshot, expected(read_of(vec![spare]), 0, false));
        let text = snapshot.to_text();
        let line = text
            .lines()
            .find(|line| line.starts_with("  codex pool 1: "))
            .expect("the pool has a line");
        let exhausted = "Exhaustion recorded. Current allowance unknown.";
        let reset = "Its recorded reset was 2026-12-22 09:00:00 UTC.";
        for words in [exhausted, reset] {
            assert!(line.contains(words), "{words} in {line}");
        }
        assert!(!line.contains('%'), "{line}");
    }

    #[test]
    fn an_attempt_the_pool_served_ends_its_own_runs_limit_even_when_the_attempt_failed() {
        let tree = scratch("overview-limit-served");
        let root = tree.path();
        let mut served = spent("spare", 0.0);
        if let EventBody::AttemptFinished { data, .. } = &mut served {
            data.failure = Some(crate::events::FailureRecord {
                kind: crate::ladder::FailureKind::Timeout,
                origin: crate::ladder::FailureOrigin::Worker,
                reason: "the attempt ran out of time".to_owned(),
                detail: None,
            });
        }
        let recorded = limit("spare", "codex", "2026-12-22T09:00:00Z");
        run_log(root, vec![recorded, served]);
        let snapshot = taken(&options_with(root, &table("spare", "codex", WINDOW, "")));
        let spare = unmeasured(Some("codex"), 1, PoolKind::SubscriptionWindow);
        assert_eq!(snapshot, expected(read_of(vec![spare]), 0, false));
    }

    #[test]
    fn a_share_left_is_rounded_down_and_only_a_floating_point_error_is_forgiven() {
        // As floats, 0.57 times 10,000 is under 5,700.
        let near = [0.57, 0.62, 0.619_999_9, 0.619_9, 0.009_999_5];
        let ends = [0.0, 1.0, 1.5, -0.1, f64::NAN];
        let percents = |shares: [f64; 5]| {
            shares.map(|share| Percent::rounded_down(left_basis_points(share)).get())
        };
        assert_eq!(percents(near), [57, 62, 61, 61, 0]);
        assert_eq!(percents(ends), [0, 100, 100, 0, 0]);
    }

    #[test]
    fn recorded_spend_that_leaves_just_under_one_percent_shows_zero() {
        let tree = scratch("overview-spend-hair");
        let root = tree.path();
        run_log(root, vec![spent("api", 99.000_05)]);
        let more = format!("monthly_allowance = 100\n{}", shares("0.0", "0.0"));
        let options = options_with(root, &table("api", "codex", "api-key", &more));
        // $99.00005 of $100 leaves 0.99995%.
        let none = Left::AtMost {
            percent: Percent::rounded_down(0),
        };
        assert_eq!(pools_of(&taken(&options))[0].left, none);
    }

    #[test]
    fn a_reading_is_kept_to_the_hundredth_of_a_percent_before_its_share_is_rounded_up() {
        let tree = scratch("overview-reading-hundredths");
        let configured = configured_of(&options_with(
            tree.path(),
            &table("home", "claude-code", WINDOW, ""),
        ));
        let used = [30.004, 30.005, 30.01].map(|used| {
            let windows = vec![json_window("five_hour", None, used, SOON)];
            let entry = entry_at("home", "claude-code", "default", FRESH, windows);
            only_pool(&configured, vec![entry]).windows[0]
                .used_percent
                .get()
        });
        assert_eq!(used, [30, 31, 31]);
    }

    #[test]
    fn a_plain_file_one_with_a_utf8_mark_and_utf16_in_either_byte_order_give_one_snapshot() {
        let tree = scratch("overview-windows-forms");
        let root = tree.path();
        let options = options_with(root, &table("home", "claude-code", WINDOW, ""));
        let entries = vec![
            read_entry("home", "claude-code", "default"),
            unread_entry("spare", "codex", None),
        ];
        let text = document(1, entries);
        let marked = [UTF8_MARK.as_slice(), text.as_bytes()].concat();
        let forms = [
            ("plain", text.as_bytes().to_vec()),
            ("utf-8-mark", marked),
            ("utf-16le", utf16_with_mark(&text, u16::to_le_bytes)),
            ("utf-16be", utf16_with_mark(&text, u16::to_be_bytes)),
        ];
        let asked = Timestamp::from_unix(DEC_22 + 14 * 3_600);
        let reading = Window {
            window: WindowPeriod::FiveHour,
            covers: Covers::Account,
            used_percent: Percent::rounded_up(1_200),
            resets_at: None,
            measured_at: None,
            received_at: asked,
        };
        // 12% used and the reserve of 20% leave 68%.
        let home = Pool {
            left: Left::AtMost {
                percent: Percent::rounded_down(6_800),
            },
            source: Some(Source::WindowsFile),
            received_at: Some(asked),
            windows: vec![reading],
            ..unmeasured(Some("claude-code"), 1, PoolKind::SubscriptionWindow)
        };
        let pools = Pools {
            pools: vec![home],
            windows_file: Some(WindowsFile {
                login: Login::AssumedSame,
                unmatched_pools: 1,
            }),
        };
        let wanted = expected(Allowance::Read(pools), 0, false);
        for (form, bytes) in forms {
            let path = root.join(format!("windows-{form}.json"));
            write_file(&path, &bytes);
            let snapshot = taken(&with_windows(&options, &path));
            assert_eq!(snapshot, wanted, "{form}");
        }
    }

    #[test]
    fn a_missing_file_a_folder_text_that_is_not_json_and_schema_2_each_give_their_error() {
        let tree = scratch("overview-windows-errors");
        let root = tree.path();
        let options = options_with(root, &table("home", "claude-code", WINDOW, ""));
        let folder = root.join("folder");
        create_dir(&folder);
        let garbled = root.join("garbled.json");
        write_file(&garbled, b"this is not JSON");
        let later = root.join("later.json");
        let entries = vec![read_entry("home", "claude-code", "default")];
        write_file(&later, document(2, entries).as_bytes());
        let cases = [
            (root.join("missing.json"), WindowsFileError::Unreadable),
            (folder, WindowsFileError::Unreadable),
            (garbled, WindowsFileError::NotAWindowsDocument),
            (later, WindowsFileError::UnsupportedFormat),
        ];
        for (path, error) in cases {
            let taken = take_at(&with_windows(&options, &path), || NOW);
            assert_eq!(taken, Err(error), "{}", path.display());
        }
    }

    #[test]
    fn an_entry_with_another_name_agent_account_kind_or_pool_kind_is_counted() {
        let tree = scratch("overview-windows-unmatched");
        let root = tree.path();
        let pools = [
            table("home", "claude-code", WINDOW, ""),
            table("office", "claude-code", WINDOW, WORK),
            table("solo", "codex", WINDOW, ""),
            table("team", "codex", WINDOW, ""),
            table("local", "codex", "unmetered", ""),
        ]
        .concat();
        let options = options_with(root, &pools);
        // The unread entry names an account kind, and only a read entry's kind is compared.
        let entries = vec![
            read_entry("home", "claude-code", "default"),
            read_entry("office", "claude-code", "profile"),
            unread_entry("team", "codex", Some("profile")),
            read_entry("elsewhere", "claude-code", "default"),
            read_entry("home", "codex", "default"),
            read_entry("solo", "codex", "profile"),
            read_entry("local", "codex", "default"),
        ];
        let path = root.join("windows.json");
        write_file(&path, document(1, entries).as_bytes());
        let snapshot = taken(&with_windows(&options, &path));
        let saved = WindowsFile {
            login: Login::AssumedSame,
            unmatched_pools: 4,
        };
        assert_eq!(saved_file_of(&snapshot), Some(&saved));
    }

    #[test]
    fn an_entry_that_was_not_read_is_no_mismatch_whatever_its_pool_is_metered_by() {
        let tree = scratch("overview-windows-not-metered");
        let root = tree.path();
        let pools = [
            table("api", "codex", "credits", ""),
            table("local", "codex", "unmetered", ""),
        ]
        .concat();
        let options = options_with(root, &pools);
        let entries = vec![
            unread_entry("api", "codex", None),
            unread_entry("local", "codex", None),
            unread_entry("elsewhere", "codex", None),
        ];
        let snapshot = taken(&saved_to(&options, &root.join("windows.json"), entries));
        let saved = WindowsFile {
            login: Login::AssumedSame,
            unmatched_pools: 1,
        };
        assert_eq!(saved_file_of(&snapshot), Some(&saved));
        assert!(
            pools_of(&snapshot)
                .iter()
                .all(|pool| pool.left_out.is_empty())
        );
    }

    #[test]
    fn a_window_for_a_model_the_engine_does_not_know_is_skipped() {
        let tree = scratch("overview-windows-unknown-model");
        let options = options_with(tree.path(), &table("home", "claude-code", WINDOW, ""));
        let account = json_window("five_hour", None, 30.0, SOON);
        let unknown_model = || json_window("week", Some("unknown"), 40.0, LATER);
        let with = |windows| {
            let entry = entry_at("home", "claude-code", "default", FRESH, windows);
            only_pool(&configured_of(&options), vec![entry])
        };
        let plain = with(vec![account.clone()]);
        assert_eq!(with(vec![account, unknown_model(), unknown_model()]), plain);
        assert_eq!((plain.windows.len(), plain.left_out.len()), (1, 0));
    }

    #[test]
    fn a_bad_saved_file_is_refused_before_the_clock_is_read() {
        let tree = scratch("overview-windows-clock");
        let root = tree.path();
        let options = options_with(root, &table("home", "claude-code", WINDOW, ""));
        let bad = root.join("bad.json");
        write_file(&bad, b"{\"schema\": 1");
        let taken = take_at(&with_windows(&options, &bad), clock_that_fails);
        assert_eq!(taken, Err(WindowsFileError::NotAWindowsDocument));
    }

    #[test]
    fn no_saved_file_error_names_the_file_or_quotes_it_and_none_has_a_source() {
        let tree = scratch("overview-windows-private");
        let folder = tree.path().join("wombatfolder");
        let options = options_with(&folder, &table("home", "claude-code", WINDOW, ""));
        let spaces = vec![b' '; MAX_SNAPSHOT_BYTES + 1];
        write_file(&folder.join("oversized.json"), &spaces);
        let garbled = format!("{MARKER} is not JSON");
        write_file(&folder.join("garbled.json"), garbled.as_bytes());
        let later = document(2, vec![read_entry(MARKER, "claude-code", "default")]);
        write_file(&folder.join("later.json"), later.as_bytes());
        let cases = [
            ("missing.json", WindowsFileError::Unreadable),
            ("oversized.json", WindowsFileError::TooLarge),
            ("garbled.json", WindowsFileError::NotAWindowsDocument),
            ("later.json", WindowsFileError::UnsupportedFormat),
        ];
        for (name, refused) in cases {
            let path = folder.join(name);
            let taken = take_at(&with_windows(&options, &path), || NOW);
            let error = taken.expect_err("the saved file is refused");
            assert_eq!(error, refused, "{name}");
            for form in [error.to_string(), format!("{error:?}")] {
                for word in [MARKER, "wombatfolder", name] {
                    assert!(!form.contains(word), "{word} in {form}");
                }
            }
            assert!(std::error::Error::source(&error).is_none(), "{name}");
        }
        for (error, message) in MESSAGES {
            assert_eq!(error.to_string(), message);
        }
    }

    #[test]
    fn the_lower_of_two_account_windows_is_shown_after_the_reserve_alone() {
        let tree = scratch("overview-readings-lower");
        let root = tree.path();
        let options = options_with(root, &table("home", "claude-code", WINDOW, ""));
        let windows = vec![
            json_window("five_hour", None, 60.0, SOON),
            json_window("week", None, 30.0, LATER),
        ];
        let entry = entry_at("home", "claude-code", "default", FRESH, windows);
        let path = root.join("windows.json");
        let snapshot = taken(&saved_to(&options, &path, vec![entry]));
        let five_hour = window_at(FIVE_HOUR, ACCOUNT, 6_000, FRESH, SOON);
        let week = window_at(WEEK, ACCOUNT, 3_000, FRESH, LATER);
        // 60% used leaves 40%, and the reserve of 20% leaves 20%: the 15% margin isn't taken off.
        let home = Pool {
            windows: vec![five_hour.clone(), week],
            ..from_file(2_000, &five_hour, windowed("claude-code", 1))
        };
        let read = read_with_file(vec![home], 0);
        assert_eq!(snapshot, expected(read, 0, false));
        let text = snapshot.to_text();
        let line = concat!(
            "\n  claude-code pool 1: at most 20% left, measured 2 min ago, ",
            "resets 2026-12-22 17:03:11 UTC\n",
        );
        assert!(text.contains(line), "{text}");
    }

    #[test]
    fn the_estimate_is_shown_when_it_is_lower_and_the_reading_on_a_tie() {
        let tree = scratch("overview-readings-tie");
        let root = tree.path();
        run_log(root, vec![spent("home", 10.0)]);
        let pools = table("home", "claude-code", WINDOW, "monthly_allowance = 40\n");
        let options = options_with(root, &pools);
        // $10 of $40 leaves 0.75, 0.6375 after the 15% margin and 0.4375 after the reserve.
        let estimate = Pool {
            left: Left::AtMost {
                percent: Percent::rounded_down(4_375),
            },
            source: Some(Source::OwnSpend),
            measured_at: Some(Timestamp::from_unix(NOW)),
            ..windowed("claude-code", 1)
        };
        let cases = [
            (30.0, 3_000, false),
            (36.24, 3_624, false),
            (36.25, 3_625, true),
            (36.26, 3_626, true),
        ];
        for (used, used_bp, from_the_file) in cases {
            let windows = vec![json_window("five_hour", None, used, SOON)];
            let entry = entry_at("home", "claude-code", "default", FRESH, windows);
            let path = root.join(format!("windows-{used_bp}.json"));
            let snapshot = taken(&saved_to(&options, &path, vec![entry]));
            let reading = window_at(FIVE_HOUR, ACCOUNT, used_bp, FRESH, SOON);
            // The reading leaves what the reserve of 20% leaves of the share not used.
            let figure = if from_the_file {
                from_file(8_000 - used_bp, &reading, windowed("claude-code", 1))
            } else {
                estimate.clone()
            };
            let home = Pool {
                windows: vec![reading],
                ..figure
            };
            let read = read_with_file(vec![home], 0);
            assert_eq!(snapshot, expected(read, 0, false), "{used}% used");
        }
    }

    #[test]
    fn a_reading_with_no_measurement_time_has_none_and_its_age_reads_as_unknown() {
        let tree = scratch("overview-readings-no-as-of");
        let root = tree.path();
        let options = options_with(root, &table("home", "claude-code", WINDOW, ""));
        let received = (None, RECEIVED);
        let windows = vec![json_window("five_hour", None, 40.0, SOON)];
        let entry = entry_at("home", "claude-code", "default", received, windows);
        let path = root.join("windows.json");
        let snapshot = taken(&saved_to(&options, &path, vec![entry]));
        let reading = window_at(FIVE_HOUR, ACCOUNT, 4_000, received, SOON);
        let home = Pool {
            windows: vec![reading.clone()],
            ..from_file(4_000, &reading, windowed("claude-code", 1))
        };
        let read = read_with_file(vec![home], 0);
        assert_eq!(snapshot, expected(read, 0, false));
        let listed = pools_of(&snapshot);
        let no_time = listed.iter().all(|pool| pool.measured_at.is_none());
        assert!(no_time, "{listed:?}");
        let text = snapshot.to_text();
        let lines = [
            concat!(
                "  claude-code pool 1: at most 40% left, received 1 min ago, ",
                "measurement age unknown, resets 2026-12-22 17:03:11 UTC",
            ),
            concat!(
                "    five-hour window (whole account): 40% used, received 1 min ago, ",
                "measurement age unknown, resets 2026-12-22 17:03:11 UTC",
            ),
        ];
        for line in lines {
            assert!(text.lines().any(|each| each == line), "{line:?} in {text}");
        }
    }

    #[test]
    fn an_entry_received_301_seconds_ahead_is_left_out_and_one_300_seconds_ahead_is_used() {
        let tree = scratch("overview-readings-received-ahead");
        let root = tree.path();
        let options = options_with(root, &table("home", "claude-code", WINDOW, ""));
        for (ahead, used) in [(300, true), (301, false)] {
            // The measurement time is the clock's own, which the engine accepts.
            let times = (Some(NOW), NOW + ahead);
            let windows = vec![json_window("five_hour", None, 30.0, SOON)];
            let entry = entry_at("home", "claude-code", "default", times, windows);
            let path = root.join(format!("windows-{ahead}.json"));
            let snapshot = taken(&saved_to(&options, &path, vec![entry]));
            let reading = window_at(FIVE_HOUR, ACCOUNT, 3_000, times, SOON);
            let home = if used {
                Pool {
                    windows: vec![reading.clone()],
                    ..from_file(5_000, &reading, windowed("claude-code", 1))
                }
            } else {
                let future = LeftOutReason::ReadingFromTheFuture;
                Pool {
                    left: unknown(UnknownReason::LeftOut(future)),
                    left_out: vec![left_out_window(FIVE_HOUR, ACCOUNT, future)],
                    ..windowed("claude-code", 1)
                }
            };
            let read = read_with_file(vec![home], 0);
            assert_eq!(snapshot, expected(read, 0, false), "{ahead} ahead");
        }
    }

    #[test]
    fn a_window_for_one_model_family_never_lowers_the_pool() {
        let tree = scratch("overview-readings-models");
        let root = tree.path();
        let pools = [
            table("home", "claude-code", WINDOW, ""),
            table("office", "claude-code", WINDOW, WORK),
        ]
        .concat();
        let options = options_with(root, &pools);
        let home_windows = vec![
            json_window("five_hour", None, 20.0, SOON),
            json_window("week", Some("opus"), 95.0, LATER),
        ];
        let office_windows = vec![json_window("week", Some("opus"), 95.0, LATER)];
        let entries = vec![
            entry_at("home", "claude-code", "default", FRESH, home_windows),
            entry_at("office", "claude-code", "profile", FRESH, office_windows),
        ];
        let path = root.join("windows.json");
        let snapshot = taken(&saved_to(&options, &path, entries));
        let five_hour = window_at(FIVE_HOUR, ACCOUNT, 2_000, FRESH, SOON);
        let opus = window_at(WEEK, Covers::OpusModels, 9_500, FRESH, LATER);
        // 20% used and the reserve of 20% leave 60%, though the Opus window is 95% used.
        let home = Pool {
            windows: vec![five_hour.clone(), opus.clone()],
            ..from_file(6_000, &five_hour, windowed("claude-code", 1))
        };
        let office = Pool {
            left: unknown(UnknownReason::OnlyModelsMeasured),
            windows: vec![opus],
            ..windowed("claude-code", 2)
        };
        let read = read_with_file(vec![home, office], 0);
        assert_eq!(snapshot, expected(read, 0, false));
        let text = snapshot.to_text();
        let line = "\n  claude-code pool 2: unknown: only some of its models were measured\n";
        assert!(text.contains(line), "{text}");
    }

    #[test]
    fn an_antigravity_pools_windows_are_gemini_models_and_its_figure_stays_unknown() {
        let tree = scratch("overview-readings-gemini");
        let root = tree.path();
        let options = options_with(root, &table("gem", "antigravity", WINDOW, ""));
        let windows = vec![
            json_window("five_hour", None, 25.0, SOON),
            json_window("week", None, 50.0, LATER),
        ];
        let entry = entry_at("gem", "antigravity", "default", FRESH, windows);
        let path = root.join("windows.json");
        let snapshot = taken(&saved_to(&options, &path, vec![entry]));
        let gemini = Covers::GeminiModels;
        let gem = Pool {
            left: unknown(UnknownReason::OnlyModelsMeasured),
            windows: vec![
                window_at(FIVE_HOUR, gemini, 2_500, FRESH, SOON),
                window_at(WEEK, gemini, 5_000, FRESH, LATER),
            ],
            ..windowed("antigravity", 1)
        };
        let read = read_with_file(vec![gem], 0);
        assert_eq!(snapshot, expected(read, 0, false));
        let text = snapshot.to_text();
        let lines = [
            "  antigravity pool 1: unknown: only some of its models were measured",
            concat!(
                "    five-hour window (Gemini models): 25% used, measured 2 min ago, ",
                "resets 2026-12-22 17:03:11 UTC",
            ),
        ];
        for line in lines {
            assert!(text.lines().any(|each| each == line), "{line:?} in {text}");
        }
    }

    #[test]
    fn a_passed_recorded_reset_stays_unknown_though_a_fresh_reading_says_10_percent_used() {
        let tree = scratch("overview-readings-limit");
        let root = tree.path();
        run_log(root, vec![limit("spare", "codex", "2026-12-22T09:00:00Z")]);
        let options = options_with(root, &table("spare", "codex", WINDOW, ""));
        let windows = vec![json_window("five_hour", None, 10.0, SOON)];
        let entry = entry_at("spare", "codex", "default", FRESH, windows);
        let path = root.join("windows.json");
        let snapshot = taken(&saved_to(&options, &path, vec![entry]));
        let spare = Pool {
            left: unknown(UnknownReason::LimitResetPassed),
            resets_at: Some(Timestamp::from_unix(DEC_22 + 9 * 3_600)),
            source: Some(Source::RunLog),
            windows: vec![window_at(FIVE_HOUR, ACCOUNT, 1_000, FRESH, SOON)],
            ..windowed("codex", 1)
        };
        let read = read_with_file(vec![spare], 0);
        assert_eq!(snapshot, expected(read, 0, false));
        let text = snapshot.to_text();
        let line = text
            .lines()
            .find(|line| line.starts_with("  codex pool 1: "))
            .expect("the pool has a line");
        let exhausted = "Exhaustion recorded. Current allowance unknown.";
        assert!(line.contains(exhausted), "{line}");
        assert!(!line.contains('%'), "{line}");
    }

    #[test]
    fn two_pools_on_one_account_both_show_the_reading() {
        let tree = scratch("overview-readings-alias");
        let root = tree.path();
        let pools = [
            table("home", "claude-code", WINDOW, ""),
            table("home-alias", "claude-code", WINDOW, ""),
        ]
        .concat();
        let options = options_with(root, &pools);
        let windows = vec![json_window("five_hour", None, 30.0, SOON)];
        let entry = entry_at("home", "claude-code", "default", FRESH, windows);
        let path = root.join("windows.json");
        let snapshot = taken(&saved_to(&options, &path, vec![entry]));
        let reading = window_at(FIVE_HOUR, ACCOUNT, 3_000, FRESH, SOON);
        let measured = |pool: Pool| Pool {
            windows: vec![reading.clone()],
            ..from_file(5_000, &reading, pool)
        };
        let home = measured(windowed("claude-code", 1));
        let home_alias = measured(alias(1, windowed("claude-code", 2)));
        let read = read_with_file(vec![home, home_alias], 0);
        assert_eq!(snapshot, expected(read, 0, false));
    }

    #[test]
    fn every_window_of_the_grid_is_listed_or_left_out_once_with_the_first_reason_that_fits() {
        let tree = scratch("overview-left-out-grid");
        let options = options_with(tree.path(), &table("home", "claude-code", WINDOW, ""));
        let configured = configured_of(&options);
        let (mut listed_300_apart, mut refused_301_apart) = (0, 0);
        for (as_of, received, resets_at) in grid() {
            let times = (as_of, received);
            let windows = vec![grid_window(resets_at)];
            let entry = entry_at("home", "claude-code", "default", times, windows);
            let pool = only_pool(&configured, vec![entry]);
            let case = format!("case {as_of:?}, {received}, {resets_at:?}");
            let placed = pool.windows.len() + pool.left_out.len();
            assert_eq!(placed, 1, "{case}: {pool:?}");
            assert_eq!(pool, grid_pool(as_of, received, resets_at), "{case}");
            let apart = as_of.and_then(|measured| measured.checked_sub(received));
            let reason = pool.left_out.first().map(|each| each.reason);
            listed_300_apart += usize::from(apart == Some(300) && reason.is_none());
            let not_usable = reason == Some(LeftOutReason::ReadingNotUsable);
            refused_301_apart += usize::from(apart == Some(301) && not_usable);
        }
        assert!(listed_300_apart > 0, "no 300 s case was listed");
        assert!(refused_301_apart > 0, "no 301 s case was refused");
    }

    #[test]
    fn an_entry_that_was_not_read_is_left_out_whole_and_its_own_reason_is_in_no_form() {
        let tree = scratch("overview-left-out-entry");
        let root = tree.path();
        let options = options_with(root, &table("home", "claude-code", WINDOW, ""));
        let not_read = LeftOutReason::PoolNotRead;
        let home = Pool {
            left: unknown(UnknownReason::LeftOut(not_read)),
            left_out: vec![entry_not_read()],
            ..windowed("claude-code", 1)
        };
        let wanted = expected(read_with_file(vec![home], 0), 0, false);
        for state in ["unavailable", "not-asked"] {
            let mut entry = unread_entry("home", "claude-code", None);
            entry["state"] = serde_json::json!(state);
            let path = root.join(format!("windows-{state}.json"));
            let saved = saved_to(&options, &path, vec![entry]);
            let snapshot = taken(&saved);
            assert_eq!(snapshot, wanted, "{state}");
            let with_names = Options {
                names: true,
                ..saved
            };
            let named = taken(&with_names);
            for shot in [snapshot, named] {
                let (json, text) = forms(&shot);
                for form in [json, text, format!("{shot:?}")] {
                    assert!(!form.contains(MARKER), "{form}");
                }
            }
        }
    }

    #[test]
    fn an_unreadable_window_is_left_out_and_an_absent_one_gives_nothing() {
        let tree = scratch("overview-left-out-unreadable");
        let root = tree.path();
        let pools = [
            table("home", "claude-code", WINDOW, ""),
            table("office", "claude-code", WINDOW, WORK),
        ]
        .concat();
        let options = options_with(root, &pools);
        let home_windows = vec![
            window_without_reading("five_hour", "unreadable"),
            window_without_reading("week", "absent"),
        ];
        let office_windows = vec![window_without_reading("five_hour", "absent")];
        let entries = vec![
            entry_at("home", "claude-code", "default", FRESH, home_windows),
            entry_at("office", "claude-code", "profile", FRESH, office_windows),
        ];
        let path = root.join("windows.json");
        let snapshot = taken(&saved_to(&options, &path, entries));
        let not_read = LeftOutReason::WindowNotRead;
        let home = Pool {
            left: unknown(UnknownReason::LeftOut(not_read)),
            left_out: vec![left_out_window(FIVE_HOUR, ACCOUNT, not_read)],
            ..windowed("claude-code", 1)
        };
        let read = read_with_file(vec![home, windowed("claude-code", 2)], 0);
        assert_eq!(snapshot, expected(read, 0, false));
    }

    #[test]
    fn a_pool_with_no_figure_gives_its_first_left_out_account_reading_before_the_other_reasons() {
        let tree = scratch("overview-left-out-order");
        let root = tree.path();
        let recorded = limit("held", "claude-code", "2026-12-22T09:00:00Z");
        run_log(root, vec![recorded]);
        let pools = [
            table("held", "claude-code", WINDOW, ""),
            table("stranger", "wibble", WINDOW, ""),
            table("first", "claude-code", WINDOW, LAB),
            table("models", "claude-code", WINDOW, WORK),
            table("reported", "claude-code", WINDOW, REPORTED),
            table("plain", "claude-code", WINDOW, SOLO),
        ]
        .concat();
        let options = options_with(root, &pools);
        let reset_gone = NOW - 60;
        let opus_reset = json_window("week", Some("opus"), 30.0, reset_gone);
        let sonnet_fresh = json_window("week", Some("sonnet"), 30.0, LATER);
        let held_windows = vec![json_window("five_hour", None, 30.0, reset_gone)];
        // A window for some models comes first, and the pool's reason passes over it.
        let first_windows = vec![
            opus_reset.clone(),
            window_without_reading("five_hour", "unreadable"),
            json_window("week", None, 30.0, reset_gone),
            sonnet_fresh.clone(),
        ];
        let models_windows = vec![opus_reset.clone(), sonnet_fresh];
        let reported_opus = vec![opus_reset.clone()];
        let plain_opus = vec![opus_reset];
        let entries = vec![
            entry_at("held", "claude-code", "default", FRESH, held_windows),
            unread_entry("stranger", "wibble", None),
            entry_at("first", "claude-code", "profile", FRESH, first_windows),
            entry_at("models", "claude-code", "profile", FRESH, models_windows),
            entry_at("reported", "claude-code", "profile", FRESH, reported_opus),
            entry_at("plain", "claude-code", "profile", FRESH, plain_opus),
        ];
        let path = root.join("windows.json");
        let snapshot = taken(&saved_to(&options, &path, entries));
        let passed = LeftOutReason::WindowResetPassed;
        let not_read = LeftOutReason::WindowNotRead;
        let opus = left_out_window(WEEK, Covers::OpusModels, passed);
        let sonnet = window_at(WEEK, Covers::SonnetModels, 3_000, FRESH, LATER);
        let held = Pool {
            left: unknown(UnknownReason::LimitResetPassed),
            resets_at: Some(Timestamp::from_unix(DEC_22 + 9 * 3_600)),
            source: Some(Source::RunLog),
            left_out: vec![left_out_window(FIVE_HOUR, ACCOUNT, passed)],
            ..windowed("claude-code", 1)
        };
        let stranger = Pool {
            left_out: vec![entry_not_read()],
            ..unusable(1, PoolKind::SubscriptionWindow)
        };
        let first = Pool {
            left: unknown(UnknownReason::LeftOut(not_read)),
            windows: vec![sonnet.clone()],
            left_out: vec![
                opus.clone(),
                left_out_window(FIVE_HOUR, ACCOUNT, not_read),
                left_out_window(WEEK, ACCOUNT, passed),
            ],
            ..windowed("claude-code", 2)
        };
        let models = Pool {
            left: unknown(UnknownReason::OnlyModelsMeasured),
            windows: vec![sonnet],
            left_out: vec![opus.clone()],
            ..windowed("claude-code", 3)
        };
        let reported = Pool {
            left: unknown(UnknownReason::NoUsableReport),
            left_out: vec![opus.clone()],
            ..windowed("claude-code", 4)
        };
        let plain = Pool {
            left_out: vec![opus],
            ..windowed("claude-code", 5)
        };
        let wanted = [held, stranger, first, models, reported, plain];
        assert_eq!(pools_of(&snapshot), wanted.as_slice());
    }

    #[test]
    fn a_window_the_pool_shows_from_another_entry_on_its_account_is_not_left_out() {
        let tree = scratch("overview-left-out-alias");
        let root = tree.path();
        let pools = [
            table("home", "claude-code", WINDOW, ""),
            table("home-alias", "claude-code", WINDOW, ""),
        ]
        .concat();
        let options = options_with(root, &pools);
        let newer = vec![json_window("five_hour", None, 30.0, SOON)];
        let older = vec![
            json_window("five_hour", None, 50.0, SOON),
            window_without_reading("week", "unreadable"),
        ];
        let stale = (Some(NOW - 1_000), NOW - 990);
        let entries = vec![
            entry_at("home", "claude-code", "default", FRESH, newer),
            entry_at("home-alias", "claude-code", "default", stale, older),
        ];
        let path = root.join("windows.json");
        let snapshot = taken(&saved_to(&options, &path, entries));
        let reading = window_at(FIVE_HOUR, ACCOUNT, 3_000, FRESH, SOON);
        let home = Pool {
            windows: vec![reading.clone()],
            ..from_file(5_000, &reading, windowed("claude-code", 1))
        };
        // The alias's own five-hour reading is too old, and the pool shows the newer one instead.
        let unreadable = left_out_window(WEEK, ACCOUNT, LeftOutReason::WindowNotRead);
        let home_alias = Pool {
            windows: vec![reading.clone()],
            left_out: vec![unreadable],
            ..from_file(5_000, &reading, alias(1, windowed("claude-code", 2)))
        };
        let read = read_with_file(vec![home, home_alias], 0);
        assert_eq!(snapshot, expected(read, 0, false));
    }

    #[test]
    fn each_recorded_limit_that_no_longer_holds_leaves_the_pool_unknown_with_its_own_reason() {
        let cases = [
            (
                Some("2026-12-22T09:00:00Z"),
                UnknownReason::LimitResetPassed,
                Some(DEC_22 + 9 * 3_600),
                "Its recorded reset was 2026-12-22 09:00:00 UTC.",
            ),
            (
                Some("2026-12-22T14:03:11Z"),
                UnknownReason::LimitResetPassed,
                Some(NOW),
                "Its recorded reset was 2026-12-22 14:03:11 UTC.",
            ),
            (
                None,
                UnknownReason::LimitWithoutReset,
                None,
                "No usable reset time was recorded.",
            ),
            (
                Some("soon"),
                UnknownReason::LimitWithoutReset,
                None,
                "No usable reset time was recorded.",
            ),
        ];
        for (index, (recorded, reason, reset, sentence)) in cases.into_iter().enumerate() {
            let tree = scratch(&format!("overview-limit-case-{index}"));
            let root = tree.path();
            run_log(root, vec![limit_with("spare", "codex", recorded)]);
            let snapshot = taken(&options_with(root, &table("spare", "codex", WINDOW, "")));
            let spare = Pool {
                left: unknown(reason),
                resets_at: reset.map(Timestamp::from_unix),
                source: Some(Source::RunLog),
                ..windowed("codex", 1)
            };
            let wanted = expected(read_of(vec![spare]), 0, false);
            assert_eq!(snapshot, wanted, "{recorded:?}");
            let text = snapshot.to_text();
            let line = text
                .lines()
                .find(|line| line.starts_with("  codex pool 1: "))
                .expect("the pool has a line");
            for words in [EXHAUSTED, sentence] {
                assert!(line.contains(words), "{words} in {line}");
            }
            assert!(!line.contains('%'), "{line}");
        }
    }

    #[test]
    fn nothing_overrides_a_passed_recorded_reset_not_unmetered_own_spend_or_a_provider_report() {
        let tree = scratch("overview-limit-overrides");
        let root = tree.path();
        let monthly = format!("{REPORTED}monthly_allowance = 100\n");
        let pools = [
            table("local", "claude-code", "unmetered", ""),
            table("api", "codex", "api-key", "monthly_allowance = 40\n"),
            table("spare", "claude-code", WINDOW, &monthly),
        ]
        .concat();
        let options = options_with(root, &pools);
        let passed = "2026-12-22T09:00:00Z";
        let recorded = vec![
            spent("api", 10.0),
            limit("local", "claude-code", passed),
            limit("api", "codex", passed),
            limit("spare", "claude-code", passed),
        ];
        run_log(root, recorded);
        // Without the limit, this report would leave the pool at most 14%.
        store_report(&options, "spare", NOW - 3 * 3_600, 60.0, NEW_YEAR);
        let snapshot = taken(&options);
        let held = |pool: Pool| Pool {
            left: unknown(UnknownReason::LimitResetPassed),
            resets_at: Some(Timestamp::from_unix(DEC_22 + 9 * 3_600)),
            source: Some(Source::RunLog),
            ..pool
        };
        let claude = Some("claude-code");
        let read = read_of(vec![
            held(unmeasured(claude, 1, PoolKind::Unmetered)),
            held(unmeasured(Some("codex"), 1, PoolKind::ApiKey)),
            held(windowed("claude-code", 2)),
        ]);
        assert_eq!(snapshot, expected(read, 0, false));
        let text = snapshot.to_text();
        let starts = [
            "  claude-code pool 1: ",
            "  codex pool 1: ",
            "  claude-code pool 2: ",
        ];
        for start in starts {
            let line = text
                .lines()
                .find(|line| line.starts_with(start))
                .expect("the pool has a line");
            assert!(line.contains(EXHAUSTED), "{line}");
            assert!(!line.contains('%'), "{line}");
        }
    }

    #[test]
    fn a_limit_recorded_under_one_pool_of_an_account_holds_the_other_in_either_order() {
        let orders = [["home", "home-alias"], ["home-alias", "home"]];
        for (index, names) in orders.into_iter().enumerate() {
            let tree = scratch(&format!("overview-limit-order-{index}"));
            let root = tree.path();
            let recorded = limit("home", "claude-code", "2026-12-22T17:00:00Z");
            run_log(root, vec![recorded]);
            let pools = names
                .map(|name| table(name, "claude-code", WINDOW, ""))
                .concat();
            let snapshot = taken(&options_with(root, &pools));
            let used_up = |pool: Pool| Pool {
                left: Left::UsedUp,
                resets_at: Some(Timestamp::from_unix(DEC_22 + 17 * 3_600)),
                source: Some(Source::RunLog),
                ..pool
            };
            let read = read_of(vec![
                used_up(windowed("claude-code", 1)),
                used_up(alias(1, windowed("claude-code", 2))),
            ]);
            assert_eq!(snapshot, expected(read, 0, false), "{names:?}");
        }
    }

    #[test]
    fn two_limits_on_one_account_with_resets_ahead_show_the_later_reset_on_both_pools() {
        let (sooner, later) = ("2026-12-22T17:00:00Z", "2026-12-22T20:00:00Z");
        let cases = [(sooner, later), (later, sooner)];
        for (index, (home, other)) in cases.into_iter().enumerate() {
            let tree = scratch(&format!("overview-limit-later-{index}"));
            let root = tree.path();
            let recorded = vec![
                limit("home", "claude-code", home),
                limit("home-alias", "claude-code", other),
            ];
            run_log(root, recorded);
            let pools = [
                table("home", "claude-code", WINDOW, ""),
                table("home-alias", "claude-code", WINDOW, ""),
            ]
            .concat();
            let snapshot = taken(&options_with(root, &pools));
            let used_up = |pool: Pool| Pool {
                left: Left::UsedUp,
                resets_at: Some(Timestamp::from_unix(DEC_22 + 20 * 3_600)),
                source: Some(Source::RunLog),
                ..pool
            };
            let read = read_of(vec![
                used_up(windowed("claude-code", 1)),
                used_up(alias(1, windowed("claude-code", 2))),
            ]);
            assert_eq!(snapshot, expected(read, 0, false), "{home}, {other}");
        }
    }

    #[test]
    fn an_explicit_pools_file_that_is_missing_refuses_the_settings() {
        let tree = scratch("overview-pools-missing");
        let root = tree.path();
        let options = Options {
            pools_path: Some(root.join("machine").join("absent.toml")),
            ..options_with(root, "")
        };
        let snapshot = taken(&options);
        let refused = Allowance::NotAvailable {
            reason: AllowanceGap::SettingsRefused,
        };
        assert_eq!(snapshot.allowance, refused);
        let text = snapshot.to_text();
        let gap = "\n  Not shown: the settings can't be used.";
        assert!(text.contains(gap), "{text}");
    }

    #[test]
    fn settings_a_run_would_refuse_for_another_reason_still_give_the_pools_and_hide_a_warning() {
        let tree = scratch("overview-run-refuses");
        let root = tree.path();
        let settings = root.join("upstroke.toml");
        write_file(&settings, b"[budgets]\nwombatmarker = 1.0\n");
        let pools = table("home", "claude-code", WINDOW, "");
        let snapshot = taken(&options_with(root, &pools));
        let home = windowed("claude-code", 1);
        assert_eq!(snapshot.allowance, read_of(vec![home]));
        assert!(snapshot.hidden_warnings > 0, "{snapshot:?}");
        let (json, text) = forms(&snapshot);
        for form in [json, text] {
            assert!(!form.contains("wombatmarker"), "{form}");
        }
    }

    #[test]
    fn a_report_that_is_missing_unreadable_or_reset_leaves_the_pool_with_no_usable_report() {
        let tree = scratch("overview-no-usable-report");
        let root = tree.path();
        let usage = concat!(
            "usage_provider = \"anthropic-cost\"\n",
            "usage_token_env = \"UPSTROKE_TEST_KEY\"\n",
            "monthly_allowance = 100\n",
        );
        let pools = [
            table("absent", "claude-code", WINDOW, &format!("{LAB}{usage}")),
            table("garbled", "claude-code", WINDOW, &format!("{WORK}{usage}")),
            table("reset", "claude-code", WINDOW, &format!("{SOLO}{usage}")),
        ]
        .concat();
        let options = options_with(root, &pools);
        let garbled = format!("{MARKER} is not JSON");
        write_file(&report_path_of(&options, "garbled"), garbled.as_bytes());
        store_report(&options, "reset", NOW - 3 * 3_600, 60.0, NOW - 60);
        let snapshot = taken(&options);
        let no_report = |number: usize| Pool {
            left: unknown(UnknownReason::NoUsableReport),
            ..windowed("claude-code", number)
        };
        let read = read_of(vec![no_report(1), no_report(2), no_report(3)]);
        assert_eq!(snapshot.allowance, read);
        assert!(snapshot.hidden_warnings > 0, "{snapshot:?}");
        let sentences = library_sentences(&options);
        assert!(!sentences.is_empty());
        let (json, text) = forms(&snapshot);
        let line = "\n  claude-code pool 3: unknown: no usable provider report.";
        assert!(text.contains(line), "{text}");
        for form in [json, text] {
            assert!(!form.contains(MARKER), "{form}");
            for sentence in &sentences {
                assert!(!form.contains(sentence.as_str()), "{sentence} in {form}");
            }
        }
    }

    #[test]
    fn a_stored_report_that_still_counts_gives_a_provider_figure_dated_when_it_was_fetched() {
        let tree = scratch("overview-provider-report");
        let root = tree.path();
        let monthly = format!("{REPORTED}monthly_allowance = 100\n");
        let options = options_with(root, &table("spare", "claude-code", WINDOW, &monthly));
        let fetched = NOW - 3 * 3_600;
        store_report(&options, "spare", fetched, 60.0, NEW_YEAR);
        let snapshot = taken(&options);
        // 60 of 100 used leaves 0.40, 0.34 after the 15% margin and 0.14 after the reserve.
        let spare = Pool {
            left: Left::AtMost {
                percent: Percent::rounded_down(1_400),
            },
            resets_at: Some(Timestamp::from_unix(NEW_YEAR)),
            source: Some(Source::ProviderReport),
            measured_at: Some(Timestamp::from_unix(fetched)),
            received_at: Some(Timestamp::from_unix(fetched)),
            ..windowed("claude-code", 1)
        };
        assert_eq!(snapshot, expected(read_of(vec![spare]), 0, false));
        let text = snapshot.to_text();
        let line = concat!(
            "\n  claude-code pool 1: at most 14% left, reported 3 h ago, ",
            "resets 2027-01-01 00:00:00 UTC\n",
        );
        assert!(text.contains(line), "{text}");
    }

    #[test]
    fn each_limit_holds_to_the_second_with_a_measurement_time_and_without_one() {
        let tree = scratch("overview-exact-limits");
        let options = options_with(tree.path(), &table("home", "claude-code", WINDOW, ""));
        let configured = configured_of(&options);
        let (old, too_old) = (NOW - 900, NOW - 901);
        let (ahead, too_far) = (NOW + 300, NOW + 301);
        let future = Some(LeftOutReason::ReadingFromTheFuture);
        let stale = Some(LeftOutReason::ReadingTooOld);
        let passed = Some(LeftOutReason::WindowResetPassed);
        let cases = [
            (Some(old), old, SOON, None),
            (Some(too_old), too_old, SOON, stale),
            (Some(ahead), NOW, SOON, None),
            (Some(too_far), NOW, SOON, future),
            (Some(NOW), ahead, SOON, None),
            (Some(NOW), too_far, SOON, future),
            (Some(MEASURED), RECEIVED, MEASURED, passed),
            (Some(MEASURED), RECEIVED, NOW, passed),
            (Some(MEASURED), RECEIVED, NOW + 1, None),
            (Some(NOW + 60), NOW, NOW, passed),
            (Some(NOW + 60), NOW, NOW + 60, passed),
            (Some(NOW + 60), NOW, NOW + 61, None),
            (None, old, SOON, None),
            (None, too_old, SOON, stale),
            (None, ahead, SOON, None),
            (None, too_far, SOON, future),
            (None, RECEIVED, RECEIVED, passed),
            (None, RECEIVED, NOW, passed),
            (None, RECEIVED, NOW + 1, None),
        ];
        for (as_of, received, resets_at, why) in cases {
            let windows = vec![grid_window(Some(resets_at))];
            let times = (as_of, received);
            let entry = entry_at("home", "claude-code", "default", times, windows);
            let pool = only_pool(&configured, vec![entry]);
            let wanted = limit_pool(as_of, received, Some(resets_at), why);
            let case = format!("case {as_of:?}, {received}, {resets_at}");
            assert_eq!(pool, wanted, "{case}");
        }
    }

    #[test]
    fn a_file_of_exactly_1_mib_is_read_and_a_larger_one_or_its_utf8_form_is_too_large() {
        let tree = scratch("overview-windows-limit");
        let root = tree.path();
        let options = options_with(root, &table("home", "claude-code", WINDOW, ""));
        let text = document(1, vec![read_entry("home", "claude-code", "default")]);
        let plain = root.join("plain.json");
        write_file(&plain, text.as_bytes());
        let wanted = taken(&with_windows(&options, &plain));
        let mut padded = text.clone().into_bytes();
        padded.resize(MIB, b' ');
        let exact = root.join("exact.json");
        write_file(&exact, &padded);
        assert_eq!(taken(&with_windows(&options, &exact)), wanted);
        padded.push(b' ');
        let over = root.join("over.json");
        write_file(&over, &padded);
        let refused = take_at(&with_windows(&options, &over), || NOW);
        assert_eq!(refused, Err(WindowsFileError::TooLarge));
        // Each of these characters takes three bytes in UTF-8 and two in UTF-16.
        let wide = "\u{4e00}".repeat(MIB / 3 + 1);
        assert!(text.len() + wide.len() > MIB);
        let utf16 = utf16_with_mark(&format!("{text}{wide}"), u16::to_le_bytes);
        assert!(utf16.len() <= MIB, "{}", utf16.len());
        let wide_path = root.join("utf-16.json");
        write_file(&wide_path, &utf16);
        let refused = take_at(&with_windows(&options, &wide_path), || NOW);
        assert_eq!(refused, Err(WindowsFileError::TooLarge));
    }

    #[cfg(unix)]
    #[test]
    fn a_named_pipe_whose_writer_is_a_thread_reads_like_a_plain_file() {
        let tree = scratch("overview-windows-pipe");
        let root = tree.path();
        let options = options_with(root, &table("home", "claude-code", WINDOW, ""));
        let text = document(1, vec![read_entry("home", "claude-code", "default")]);
        let plain = root.join("plain.json");
        write_file(&plain, text.as_bytes());
        let wanted = taken(&with_windows(&options, &plain));
        let fifo = root.join("windows.fifo");
        crate::workspace_manager::fixture::make_fifo(&fifo);
        let piped = with_windows(&options, &fifo);
        let writer = std::thread::spawn(move || write_file(&fifo, text.as_bytes()));
        let (sent, received) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || sent.send(take_at(&piped, || NOW)).is_ok());
        // A reader or writer that hangs fails the test here instead of holding it.
        let read = received
            .recv_timeout(Duration::from_secs(60))
            .expect("the pipe is read before the deadline");
        assert_eq!(read, Ok(wanted));
        writer.join().expect("the writer ends");
        let delivered = reader.join().expect("the reader ends");
        assert!(delivered);
    }

    #[cfg(unix)]
    #[test]
    fn the_zero_device_is_read_only_to_the_limit_and_is_too_large() {
        let tree = scratch("overview-windows-zero");
        let options = options_with(tree.path(), &table("home", "claude-code", WINDOW, ""));
        let zero = with_windows(&options, Path::new("/dev/zero"));
        let refused = take_at(&zero, || NOW);
        assert_eq!(refused, Err(WindowsFileError::TooLarge));
    }

    #[test]
    fn a_document_for_no_pool_is_only_counted_and_one_for_two_pools_uses_its_matching_entry() {
        let tree = scratch("overview-windows-matching");
        let root = tree.path();
        let options = options_with(root, &table("home", "claude-code", WINDOW, ""));
        let elsewhere = read_entry("elsewhere", "claude-code", "default");
        let path = root.join("no-pool.json");
        let snapshot = taken(&saved_to(&options, &path, vec![elsewhere.clone()]));
        let unread = read_with_file(vec![windowed("claude-code", 1)], 1);
        assert_eq!(snapshot, expected(unread, 0, false));
        let text = snapshot.to_text();
        let line = "\n  1 entry in the saved windows file matches no pool set up here.\n";
        assert!(text.contains(line), "{text}");
        let windows = vec![json_window("five_hour", None, 30.0, SOON)];
        let home = entry_at("home", "claude-code", "default", FRESH, windows);
        let path = root.join("two-pools.json");
        let snapshot = taken(&saved_to(&options, &path, vec![elsewhere, home]));
        let reading = window_at(FIVE_HOUR, ACCOUNT, 3_000, FRESH, SOON);
        // 30% used and the reserve of 20% leave 50%.
        let measured = Pool {
            windows: vec![reading.clone()],
            ..from_file(5_000, &reading, windowed("claude-code", 1))
        };
        let read = read_with_file(vec![measured], 1);
        assert_eq!(snapshot, expected(read, 0, false));
    }

    #[test]
    fn a_repeated_entry_or_window_a_month_a_cut_document_and_an_empty_file_are_no_documents() {
        let tree = scratch("overview-windows-not-documents");
        let root = tree.path();
        let options = options_with(root, &table("home", "claude-code", WINDOW, ""));
        let home = read_entry("home", "claude-code", "default");
        let whole = document(1, vec![home.clone()]);
        let duplicate = document(1, vec![home.clone(), home]);
        let week = || json_window("week", Some("fable"), 30.0, LATER);
        let twice = entry_at(
            "home",
            "claude-code",
            "default",
            FRESH,
            vec![week(), week()],
        );
        let twice = document(1, vec![twice]);
        let month = vec![json_window("month", None, 30.0, SOON)];
        let monthly = entry_at("home", "claude-code", "default", FRESH, month);
        let monthly = document(1, vec![monthly]);
        let cut = whole.as_bytes().get(..whole.len() / 2).expect("half");
        let cases: [(&str, &[u8]); 5] = [
            ("duplicate.json", duplicate.as_bytes()),
            ("window-twice.json", twice.as_bytes()),
            ("month.json", monthly.as_bytes()),
            ("cut.json", cut),
            ("empty.json", b""),
        ];
        let not_a_document = Err(WindowsFileError::NotAWindowsDocument);
        for (name, bytes) in cases {
            let path = root.join(name);
            write_file(&path, bytes);
            let refused = take_at(&with_windows(&options, &path), || NOW);
            assert_eq!(refused, not_a_document, "{name}");
        }
    }

    #[test]
    fn a_missing_saved_file_is_the_answer_even_when_the_settings_are_refused() {
        let tree = scratch("overview-windows-first");
        let root = tree.path();
        let settings = root.join("upstroke.toml");
        write_file(&settings, b"[capacity]\nscope = \"galaxy\"\n");
        let options = options_with(root, &table("home", "claude-code", WINDOW, ""));
        let settings_refused = Allowance::NotAvailable {
            reason: AllowanceGap::SettingsRefused,
        };
        assert_eq!(taken(&options).allowance, settings_refused);
        let missing = with_windows(&options, &root.join("missing.json"));
        let result = take_at(&missing, clock_that_fails);
        assert_eq!(result, Err(WindowsFileError::Unreadable));
    }

    #[test]
    fn no_marker_is_in_any_form_and_with_names_only_the_configured_pools_names_are() {
        let tree = scratch("overview-markers");
        let root = tree.path().join("koalamarker");
        let pools_path = root.join("numbatmarker").join("pools.toml");
        let pools = [
            table("aardvarkmarker", "claude-code", WINDOW, MARKED_KEYS),
            table("bandicootmarker", "emumarker", WINDOW, ""),
        ]
        .concat();
        write_file(&pools_path, pools.as_bytes());
        marked_run_log(&root);
        let windows = root.join("wallabymarker.json");
        let stranger = unread_entry("jerboamarker", "potoroomarker", None);
        write_file(&windows, document(1, vec![stranger]).as_bytes());
        let options = Options {
            repo_root: root.clone(),
            pools_path: Some(pools_path),
            names: false,
            windows_file: Some(windows),
        };
        let hidden = taken(&options);
        let shown = taken(&Options {
            names: true,
            ..options
        });
        let held = pools_of(&hidden).first().map(|pool| pool.left);
        assert_eq!(held, Some(Left::UsedUp), "{hidden:?}");
        let unmatched = WindowsFile {
            login: Login::AssumedSame,
            unmatched_pools: 1,
        };
        assert_eq!(saved_file_of(&hidden), Some(&unmatched));
        let names: Vec<Option<&str>> = pools_of(&shown)
            .iter()
            .map(|pool| pool.name.as_deref())
            .collect();
        assert_eq!(names, POOL_MARKERS.map(Some));
        let never = [OTHER_MARKERS.as_slice(), UNKNOWN_AGENTS.as_slice()].concat();
        for form in every_form(&hidden) {
            for marker in POOL_MARKERS.iter().chain(&never) {
                assert!(!form.contains(marker), "{marker} in {form}");
            }
        }
        for form in every_form(&shown) {
            for marker in POOL_MARKERS {
                assert!(form.contains(marker), "{marker} not in {form}");
            }
            for marker in &never {
                assert!(!form.contains(marker), "{marker} in {form}");
            }
        }
    }

    #[test]
    fn taking_a_snapshot_and_drawing_both_forms_changes_adds_and_touches_no_path() {
        let tree = scratch("overview-no-writes");
        let root = tree.path();
        let monthly = format!("{REPORTED}monthly_allowance = 100\n");
        let options = options_with(root, &table("spare", "claude-code", WINDOW, &monthly));
        run_log(root, vec![spent("spare", 10.0)]);
        store_report(&options, "spare", NOW - 3 * 3_600, 60.0, NEW_YEAR);
        let windows = vec![json_window("five_hour", None, 30.0, SOON)];
        let entry = entry_at("spare", "claude-code", "profile", FRESH, windows);
        let path = root.join("windows.json");
        let saved = saved_to(&options, &path, vec![entry]);
        let before = listing(root);
        let log = crate::rundir::public_dir(root, RUN).join(crate::rundir::EVENT_LOG);
        let pools_path = options.pools_path.clone().expect("a pools file is named");
        let written = [pools_path, report_path_of(&options, "spare"), path, log];
        for file in &written {
            let listed = before
                .iter()
                .any(|(each, bytes, _)| each == file && bytes.is_some());
            assert!(listed, "{} is not listed", file.display());
        }
        let snapshot = taken(&saved);
        let unmatched = saved_file_of(&snapshot).map(|file| file.unmatched_pools);
        assert_eq!(unmatched, Some(0), "{snapshot:?}");
        let (json, text) = forms(&snapshot);
        assert!(!json.is_empty() && !text.is_empty());
        assert_eq!(listing(root), before);
    }

    #[cfg(unix)]
    #[test]
    fn a_snapshot_starts_no_program_where_a_capacity_report_starts_one() {
        use crate::runner::container::write_program_in_its_own_process;
        use crate::workspace_manager::fixture::run_kill_child_within;

        let tree = scratch("overview-no-program");
        let root = tree.path();
        let (bin, marks, home) = (root.join("bin"), root.join("marks"), root.join("home"));
        for folder in [&bin, &marks, &home] {
            create_dir(folder);
        }
        for program in TRAPPED_PROGRAMS {
            let mark = format!("\"$UPSTROKE_TEST_MARKS/{program}.$$\"");
            let script = format!("#!/bin/sh\n: > {mark}\nexit 0\n");
            write_program_in_its_own_process(&bin.join(program), &script);
        }
        for agent in TRAPPED_AGENTS {
            assert!(crate::agent::by_id(agent).is_some(), "{agent}");
        }
        let pools = TRAPPED_AGENTS
            .map(|agent| table(agent, agent, WINDOW, ""))
            .concat();
        options_with(root, &pools);
        let entries = vec![read_entry("claude-code", "claude-code", "default")];
        write_file(&root.join("windows.json"), document(1, entries).as_bytes());
        let env = [
            ("PATH", bin.as_os_str()),
            ("HOME", home.as_os_str()),
            ("UPSTROKE_TEST_MARKS", marks.as_os_str()),
            ("UPSTROKE_TEST_TREE", root.as_os_str()),
        ];
        // The snapshot goes first, so that any mark it leaves can't be the control's.
        for (child, marked) in [(SNAPSHOT_CHILD, false), (REPORT_CHILD, true)] {
            let bound = Duration::from_secs(120);
            let status =
                run_kill_child_within(child, &env, bound).expect("the child ends within its bound");
            assert!(status.success(), "{child}: {status:?}");
            let listed = std::fs::read_dir(&marks).expect("the marks folder lists");
            let left = listed.count();
            assert_eq!(left > 0, marked, "{child} left {left} marks");
        }
    }

    /// The child of `a_snapshot_starts_no_program_where_a_capacity_report_starts_one`: a snapshot
    /// of every built-in agent's pool and a windows file, drawn in both forms.
    #[cfg(unix)]
    #[test]
    #[ignore = "started by a_snapshot_starts_no_program_where_a_capacity_report_starts_one"]
    fn snapshot_under_trapped_programs_child() {
        let options = trapped_options();
        let snapshot = taken(&options);
        let listed = pools_of(&snapshot).len();
        assert_eq!(listed, TRAPPED_AGENTS.len(), "{snapshot:?}");
        let unmatched = saved_file_of(&snapshot).map(|file| file.unmatched_pools);
        assert_eq!(unmatched, Some(0), "{snapshot:?}");
        let (json, text) = forms(&snapshot);
        assert!(!json.is_empty() && !text.is_empty());
    }

    /// The control child of `a_snapshot_starts_no_program_where_a_capacity_report_starts_one`: a
    /// capacity report with the built-in adapters, which probes the agents' programs.
    #[cfg(unix)]
    #[test]
    #[ignore = "started by a_snapshot_starts_no_program_where_a_capacity_report_starts_one"]
    fn report_under_trapped_programs_child() {
        let options = trapped_options();
        let asked = crate::capacity::CapacityOptions {
            pools_path: options.pools_path,
            repo_root: options.repo_root,
            now_unix: Some(NOW),
            ..crate::capacity::CapacityOptions::default()
        };
        // Only the programs it starts matter here, not what it reports.
        let _ = crate::capacity::report(&asked, &crate::agent::BuiltinAdapters);
    }

    fn table(name: &str, agent: &str, kind: &str, more: &str) -> String {
        format!("[pools.{name}]\nkind = \"{kind}\"\nagent = \"{agent}\"\n{more}")
    }

    fn shares(reserve: &str, margin: &str) -> String {
        format!("reserve = {reserve}\nsafety_margin = {margin}\n")
    }

    fn options_with(root: &Path, pools: &str) -> Options {
        let pools_path = root.join("machine").join("pools.toml");
        write_file(&pools_path, pools.as_bytes());
        Options {
            repo_root: root.to_path_buf(),
            pools_path: Some(pools_path),
            names: false,
            windows_file: None,
        }
    }

    fn with_windows(options: &Options, path: &Path) -> Options {
        Options {
            windows_file: Some(path.to_path_buf()),
            ..options.clone()
        }
    }

    fn two_agents(root: &Path) -> Options {
        let pools = [
            table("home", "claude-code", WINDOW, ""),
            table("team", "codex", WINDOW, WORK),
            table("office", "claude-code", WINDOW, WORK),
            table("office-alias", "claude-code", WINDOW, WORK),
            table("solo", "codex", WINDOW, ""),
            table("home-alias", "claude-code", WINDOW, ""),
            table("team-alias", "codex", WINDOW, WORK),
        ]
        .concat();
        options_with(root, &pools)
    }

    fn two_agents_pools() -> Vec<Pool> {
        let (claude, codex) = (Some("claude-code"), Some("codex"));
        let window = PoolKind::SubscriptionWindow;
        vec![
            unmeasured(claude, 1, window),
            unmeasured(codex, 1, window),
            unmeasured(claude, 2, window),
            alias(2, unmeasured(claude, 3, window)),
            unmeasured(codex, 2, window),
            alias(1, unmeasured(claude, 4, window)),
            alias(1, unmeasured(codex, 3, window)),
        ]
    }

    fn taken(options: &Options) -> Snapshot {
        take_at(options, || NOW).expect("the snapshot is taken")
    }

    fn forms(snapshot: &Snapshot) -> (String, String) {
        let json = snapshot.to_json().expect("the snapshot serializes");
        (json, snapshot.to_text())
    }

    fn expected(allowance: Allowance, hidden_warnings: usize, names_shown: bool) -> Snapshot {
        Snapshot {
            schema: crate::overview::SCHEMA,
            upstroke_version: env!("CARGO_PKG_VERSION"),
            taken_at: Timestamp::from_unix(NOW),
            names_shown,
            queue: Queue::NotAvailable {
                reason: QueueGap::NotReadByThisVersion,
            },
            allowance,
            grants: Grants::NotAvailable {
                reason: GrantsGap::NoRunAsksYet,
            },
            hidden_warnings,
        }
    }

    fn read_of(pools: Vec<Pool>) -> Allowance {
        Allowance::Read(Pools {
            pools,
            windows_file: None,
        })
    }

    fn pools_of(snapshot: &Snapshot) -> &[Pool] {
        match &snapshot.allowance {
            Allowance::Read(pools) => &pools.pools,
            Allowance::NotAvailable { reason } => panic!("no pools were read: {reason:?}"),
        }
    }

    fn unmeasured(agent: Option<&'static str>, number: usize, kind: PoolKind) -> Pool {
        Pool {
            agent,
            number,
            name: None,
            kind,
            same_account_as: None,
            reserve_percent: Percent::rounded_up(2_000),
            safety_margin_percent: Percent::rounded_up(1_500),
            left: Left::Unknown {
                reason: UnknownReason::NotMeasured,
            },
            resets_at: None,
            source: None,
            measured_at: None,
            received_at: None,
            windows: Vec::new(),
            left_out: Vec::new(),
        }
    }

    fn unusable(number: usize, kind: PoolKind) -> Pool {
        Pool {
            left: unknown(UnknownReason::AgentNotKnown),
            ..unmeasured(None, number, kind)
        }
    }

    /// Writes a run log of schema 3 under `root` the way the capacity tests write one, a line of
    /// JSON per event, each event dated `STAMPED`.
    fn run_log(root: &Path, recorded: Vec<EventBody>) {
        let mut bytes = Vec::new();
        for body in [run_started()].into_iter().chain(recorded) {
            let event = Event {
                ts: STAMPED.to_owned(),
                body,
            };
            bytes.extend(serde_json::to_vec(&event).expect("the event serializes"));
            bytes.push(b'\n');
        }
        let log = crate::rundir::public_dir(root, RUN).join(crate::rundir::EVENT_LOG);
        write_file(&log, &bytes);
    }

    fn run_started() -> EventBody {
        EventBody::RunStarted {
            data: Box::new(RunStarted {
                schema: crate::events::SCHEMA_VERSION,
                upstroke_version: "0.1.0-overview".to_owned(),
                run_id: RUN.to_owned(),
                branch: format!("upstroke/run-{RUN}"),
                base_sha: "a".repeat(40),
                plan_path: "docs/plan.md".to_owned(),
                config_path: None,
                plan_hash: "overview-plan-hash".to_owned(),
                normalized_plan_digest: None,
                private_dir: format!("/var/lib/upstroke/runs/{RUN}"),
                gates: Vec::new(),
                gates_from_config: false,
                interaction_mode: "never".to_owned(),
                chains: Vec::new(),
                effort_policy: None,
                gate_cmds: None,
                reviews: None,
            }),
        }
    }

    fn limit(pool: &str, agent: &str, reset_at: &str) -> EventBody {
        limit_with(pool, agent, Some(reset_at))
    }

    fn limit_with(pool: &str, agent: &str, reset_at: Option<&str>) -> EventBody {
        EventBody::PoolExhausted {
            task: "t-limit".to_owned(),
            data: PoolExhausted {
                pool: pool.to_owned(),
                agent: agent.to_owned(),
                reset_at: reset_at.map(str::to_owned),
                detail: "You've hit your limit".to_owned(),
            },
        }
    }

    fn spent(pool: &str, cost_usd: f64) -> EventBody {
        EventBody::AttemptFinished {
            task: "t-spend".to_owned(),
            attempt: 1,
            rung: 0,
            profile: "default".to_owned(),
            data: Box::new(AttemptRecord {
                attempt: 1,
                tier: "small".to_owned(),
                model: "m".to_owned(),
                pool: Some(pool.to_owned()),
                resumed: false,
                duration: Duration::ZERO,
                cost_usd: Some(cost_usd),
                reviews: Vec::new(),
                session_id: None,
                usage: None,
                failure: None,
            }),
            parking: None,
            transition: None,
            prepared_commit: None,
        }
    }

    fn alias(first: usize, pool: Pool) -> Pool {
        Pool {
            same_account_as: Some(first),
            ..pool
        }
    }

    fn with_name(name: &str, pool: Pool) -> Pool {
        Pool {
            name: Some(name.to_owned()),
            ..pool
        }
    }

    fn shares_of(pool: &Pool) -> (u8, u8) {
        (pool.reserve_percent.get(), pool.safety_margin_percent.get())
    }

    fn document(schema: u32, entries: Vec<serde_json::Value>) -> String {
        let value = serde_json::json!({
            "schema": schema,
            "asked_at": ASKED,
            "pools": entries
        });
        value.to_string()
    }

    fn read_entry(pool: &str, agent: &str, account: &str) -> serde_json::Value {
        serde_json::json!({
            "pool": pool,
            "agent": agent,
            "account": account,
            "state": "read",
            "reason": null,
            "received_at": ASKED,
            "as_of": null,
            "age_seconds": null,
            "model_windows": "read",
            "windows": [{
                "window": "five_hour",
                "model": null,
                "state": "read",
                "used_percent": 12,
                "resets_at": null
            }]
        })
    }

    fn unread_entry(pool: &str, agent: &str, account: Option<&str>) -> serde_json::Value {
        serde_json::json!({
            "pool": pool,
            "agent": agent,
            "account": account,
            "state": "unavailable",
            "reason": MARKER,
            "received_at": null,
            "as_of": null,
            "age_seconds": null,
            "model_windows": null,
            "windows": []
        })
    }

    fn utf16_with_mark(text: &str, bytes_of: fn(u16) -> [u8; 2]) -> Vec<u8> {
        std::iter::once(0xFEFF)
            .chain(text.encode_utf16())
            .flat_map(bytes_of)
            .collect()
    }

    fn saved_file_of(snapshot: &Snapshot) -> Option<&WindowsFile> {
        match &snapshot.allowance {
            Allowance::Read(pools) => pools.windows_file.as_ref(),
            Allowance::NotAvailable { reason } => panic!("no pools were read: {reason:?}"),
        }
    }

    fn clock_that_fails() -> u64 {
        panic!("the clock was read before the saved file")
    }

    fn saved_to(options: &Options, path: &Path, entries: Vec<serde_json::Value>) -> Options {
        write_file(path, document(1, entries).as_bytes());
        with_windows(options, path)
    }

    fn entry_at(
        pool: &str,
        agent: &str,
        account: &str,
        (as_of, received): (Option<u64>, u64),
        windows: Vec<serde_json::Value>,
    ) -> serde_json::Value {
        let age_seconds = as_of.map(|measured| received.saturating_sub(measured));
        serde_json::json!({
            "pool": pool,
            "agent": agent,
            "account": account,
            "state": "read",
            "reason": null,
            "received_at": rfc3339_utc(received),
            "as_of": as_of.map(rfc3339_utc),
            "age_seconds": age_seconds,
            "model_windows": "read",
            "windows": windows
        })
    }

    fn json_window(period: &str, model: Option<&str>, used: f64, at: u64) -> serde_json::Value {
        serde_json::json!({
            "window": period,
            "model": model,
            "state": "read",
            "used_percent": used,
            "resets_at": rfc3339_utc(at)
        })
    }

    fn window_at(
        window: WindowPeriod,
        covers: Covers,
        used_bp: u32,
        (as_of, received): (Option<u64>, u64),
        resets: u64,
    ) -> Window {
        Window {
            window,
            covers,
            used_percent: Percent::rounded_up(used_bp),
            resets_at: Some(Timestamp::from_unix(resets)),
            measured_at: as_of.map(Timestamp::from_unix),
            received_at: Timestamp::from_unix(received),
        }
    }

    fn windowed(agent: &'static str, number: usize) -> Pool {
        unmeasured(Some(agent), number, PoolKind::SubscriptionWindow)
    }

    fn from_file(left_bp: u32, reading: &Window, pool: Pool) -> Pool {
        Pool {
            left: Left::AtMost {
                percent: Percent::rounded_down(left_bp),
            },
            resets_at: reading.resets_at,
            source: Some(Source::WindowsFile),
            measured_at: reading.measured_at,
            received_at: Some(reading.received_at),
            ..pool
        }
    }

    fn read_with_file(pools: Vec<Pool>, unmatched_pools: usize) -> Allowance {
        Allowance::Read(Pools {
            pools,
            windows_file: Some(WindowsFile {
                login: Login::AssumedSame,
                unmatched_pools,
            }),
        })
    }

    fn window_without_reading(period: &str, state: &str) -> serde_json::Value {
        serde_json::json!({
            "window": period,
            "model": null,
            "state": state,
            "used_percent": null,
            "resets_at": null
        })
    }

    fn left_out_window(window: WindowPeriod, covers: Covers, reason: LeftOutReason) -> LeftOut {
        LeftOut {
            window: Some(window),
            covers: Some(covers),
            reason,
        }
    }

    fn entry_not_read() -> LeftOut {
        LeftOut {
            window: None,
            covers: None,
            reason: LeftOutReason::PoolNotRead,
        }
    }

    fn configured_of(options: &Options) -> Vec<crate::capacity::Pool> {
        let mut warnings = Vec::new();
        let root = &options.repo_root;
        let pools_path = options.pools_path.as_deref();
        let loaded = crate::config::load_for_report(None, root, pools_path, &mut warnings);
        loaded.expect("the pools file loads").pools
    }

    /// The one pool of `configured`, with a document of `entries` read at `NOW`.
    fn only_pool(configured: &[crate::capacity::Pool], entries: Vec<serde_json::Value>) -> Pool {
        let text = document(1, entries);
        let saved = decode_cli_windows_json(text.as_bytes()).expect("the document decodes");
        let pools = shown(configured, &Gathered::default(), Some(&saved), false, NOW);
        let Ok([pool]) = <[Pool; 1]>::try_from(pools) else {
            panic!("the pools file sets up one pool");
        };
        pool
    }

    /// Measurement times and times of receipt 0, 1, 900 and 901 seconds old and 1, 300 and 301
    /// ahead, with no measurement time too, each with no reset and with resets a second before, at
    /// and a second after the clock and the reading.
    fn grid() -> Vec<(Option<u64>, u64, Option<u64>)> {
        let old = [0, 1, 900, 901].map(|age| NOW - age);
        let ahead = [1, 300, 301].map(|lead| NOW + lead);
        let times = [old.as_slice(), ahead.as_slice()].concat();
        let measured = times.iter().copied().map(Some).chain([None]);
        let mut cases = Vec::new();
        for as_of in measured {
            for &received in &times {
                let observed = as_of.unwrap_or(received);
                let resets = [NOW, observed].into_iter().flat_map(|t| [t - 1, t, t + 1]);
                for resets_at in resets.map(Some).chain([None]) {
                    cases.push((as_of, received, resets_at));
                }
            }
        }
        cases
    }

    fn grid_window(resets_at: Option<u64>) -> serde_json::Value {
        serde_json::json!({
            "window": "five_hour",
            "model": null,
            "state": "read",
            "used_percent": 30,
            "resets_at": resets_at.map(rfc3339_utc)
        })
    }

    /// The reason a grid case is left out for, with the engine's limits written out: 300 seconds
    /// ahead of the clock, 900 seconds old, and 300 seconds from receipt to measurement.
    fn first_reason(
        as_of: Option<u64>,
        received: u64,
        resets_at: Option<u64>,
    ) -> Option<LeftOutReason> {
        let observed = as_of.unwrap_or(received);
        let ahead = |time: u64| time > NOW + 300;
        if as_of.is_some_and(ahead) || ahead(received) {
            Some(LeftOutReason::ReadingFromTheFuture)
        } else if NOW.saturating_sub(observed) > 900 {
            Some(LeftOutReason::ReadingTooOld)
        } else if resets_at.is_some_and(|reset| reset <= NOW.max(observed)) {
            Some(LeftOutReason::WindowResetPassed)
        } else if as_of.is_some_and(|measured| measured > received + 300) {
            Some(LeftOutReason::ReadingNotUsable)
        } else {
            None
        }
    }

    /// The pool a grid case gives: its window listed, or left out for the first reason that fits.
    fn grid_pool(as_of: Option<u64>, received: u64, resets_at: Option<u64>) -> Pool {
        let why = first_reason(as_of, received, resets_at);
        limit_pool(as_of, received, resets_at, why)
    }

    /// The pool a case gives: its window listed when `why` is `None`, else left out for `why`.
    fn limit_pool(
        as_of: Option<u64>,
        received: u64,
        resets_at: Option<u64>,
        why: Option<LeftOutReason>,
    ) -> Pool {
        let Some(why) = why else {
            let reading = Window {
                window: FIVE_HOUR,
                covers: ACCOUNT,
                used_percent: Percent::rounded_up(3_000),
                resets_at: resets_at.map(Timestamp::from_unix),
                measured_at: as_of.map(Timestamp::from_unix),
                received_at: Timestamp::from_unix(received),
            };
            // 30% used and the reserve of 20% leave 50%.
            return Pool {
                windows: vec![reading.clone()],
                ..from_file(5_000, &reading, windowed("claude-code", 1))
            };
        };
        Pool {
            left: unknown(UnknownReason::LeftOut(why)),
            left_out: vec![left_out_window(FIVE_HOUR, ACCOUNT, why)],
            ..windowed("claude-code", 1)
        }
    }

    /// Stores a provider report for `pool` in the machine folder of `options`, fetched at
    /// `fetched`, with one window that has `used` of the pool's allowance and resets at `resets`.
    fn store_report(options: &Options, pool: &str, fetched: u64, used: f64, resets: u64) {
        let report = serde_json::json!({
            "schema": 1,
            "pool": pool,
            "provider": "anthropic-cost",
            "token_env": "UPSTROKE_TEST_KEY",
            "fetched_at": rfc3339_utc(fetched),
            "windows": [{
                "label": "month",
                "used_amount": used,
                "resets_at": rfc3339_utc(resets)
            }]
        });
        let path = report_path_of(options, pool);
        write_file(&path, report.to_string().as_bytes());
    }

    fn report_path_of(options: &Options, pool: &str) -> std::path::PathBuf {
        let pools_path = options.pools_path.as_deref();
        let machine = pools_path
            .and_then(Path::parent)
            .expect("the pools file is in a folder");
        let store = crate::capacity::usage::store_dir(machine);
        crate::capacity::usage::report_path(&store, pool)
    }

    /// Every warning and note the capacity library writes about the pools of `options` at `NOW`.
    fn library_sentences(options: &Options) -> Vec<String> {
        let mut warnings = Vec::new();
        let root = &options.repo_root;
        let pools_path = options.pools_path.as_deref();
        let loaded = crate::config::load_for_report(None, root, pools_path, &mut warnings);
        let config = loaded.expect("the settings load");
        let gathered = crate::capacity::machine::gather(
            &GatherOptions {
                scope: config.capacity_scope,
                repo_root: root,
                machine_dir: config.machine_dir.as_deref(),
                pools: &config.pools,
                now_unix: NOW,
            },
            &mut warnings,
        );
        let estimates = crate::capacity::estimate_gathered(&config.pools, &gathered);
        warnings.extend(gathered.report_notes.into_values().flatten());
        warnings.extend(estimates.into_iter().flat_map(|estimate| estimate.notes));
        warnings
    }

    /// Writes the run log of `RUN` under `root` with a made-up marker in every free-text field: its
    /// paths, its branch, both task ids, the attempt's profile and model, and the limit's detail.
    fn marked_run_log(root: &Path) {
        let EventBody::RunStarted { mut data } = run_started() else {
            panic!("a run starts with run_started");
        };
        data.branch = "upstroke/galahmarker".to_owned();
        data.plan_path = "docs/ibismarker.md".to_owned();
        data.private_dir = "/var/lib/jabirumarker".to_owned();
        data.config_path = Some("kookaburramarker.toml".into());
        let limit = EventBody::PoolExhausted {
            task: "t-lyrebirdmarker".to_owned(),
            data: PoolExhausted {
                pool: "aardvarkmarker".to_owned(),
                agent: "claude-code".to_owned(),
                reset_at: Some("2026-12-22T17:00:00Z".to_owned()),
                detail: "magpiemarker".to_owned(),
            },
        };
        let EventBody::AttemptFinished {
            attempt,
            rung,
            data: mut record,
            parking,
            transition,
            prepared_commit,
            ..
        } = spent("bandicootmarker", 1.0)
        else {
            panic!("spent finishes an attempt");
        };
        record.model = "mopokemarker".to_owned();
        let attempt = EventBody::AttemptFinished {
            task: "t-nightjarmarker".to_owned(),
            attempt,
            rung,
            profile: "owletmarker".to_owned(),
            data: record,
            parking,
            transition,
            prepared_commit,
        };
        let mut bytes = Vec::new();
        for body in [EventBody::RunStarted { data }, limit, attempt] {
            let event = Event {
                ts: STAMPED.to_owned(),
                body,
            };
            bytes.extend(serde_json::to_vec(&event).expect("the event serializes"));
            bytes.push(b'\n');
        }
        let log = crate::rundir::public_dir(root, RUN).join(crate::rundir::EVENT_LOG);
        write_file(&log, &bytes);
    }

    /// The snapshot's JSON, its text and its `Debug` form.
    fn every_form(snapshot: &Snapshot) -> [String; 3] {
        let (json, text) = forms(snapshot);
        [json, text, format!("{snapshot:?}")]
    }

    /// Every path under `root`, `root` too, with a file's bytes and each path's modification time.
    fn listing(root: &Path) -> Vec<(std::path::PathBuf, Option<Vec<u8>>, std::time::SystemTime)> {
        let mut found = Vec::new();
        let mut pending = vec![root.to_path_buf()];
        while let Some(path) = pending.pop() {
            let metadata = std::fs::symlink_metadata(&path).expect("the path's metadata reads");
            let modified = metadata.modified().expect("the modification time reads");
            let bytes = if metadata.is_dir() {
                let entries = std::fs::read_dir(&path).expect("the folder lists");
                pending.extend(entries.map(|entry| entry.expect("the entry reads").path()));
                None
            } else {
                Some(std::fs::read(&path).expect("the file reads"))
            };
            found.push((path, bytes, modified));
        }
        found.sort();
        found
    }

    /// The options of the tree the parent named, with its pools file and its windows file.
    #[cfg(unix)]
    fn trapped_options() -> Options {
        let tree = crate::util::test_ambient::env_var_os("UPSTROKE_TEST_TREE")
            .expect("the parent names the tree");
        let root = std::path::PathBuf::from(tree);
        Options {
            repo_root: root.clone(),
            pools_path: Some(root.join("machine").join("pools.toml")),
            names: true,
            windows_file: Some(root.join("windows.json")),
        }
    }
}
