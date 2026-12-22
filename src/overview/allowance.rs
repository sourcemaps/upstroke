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
    Allowance, AllowanceGap, Left, Login, Options, Percent, Pool, Pools, Source, Timestamp,
    UnknownReason, WindowsFile,
};
use crate::capacity::calibrate::{
    AccountSlot, BP_SCALE, MAX_SNAPSHOT_BYTES, PoolSpec, PoolWindows, PoolWindowsState,
    SnapshotDefect, WindowsSnapshot, decode_cli_windows_json,
};
use crate::capacity::machine::GatherOptions;
use crate::capacity::usage::unix_from_rfc3339;
use crate::capacity::{Confidence, Gathered, PoolEstimate, PoolKind, Remaining, Reported};

/// A share this close under a whole basis point counts as that point, so that a share worked out
/// as 0.62 and stored as 0.6199999 is still 62%.
const SHARE_TOLERANCE: f64 = 1e-6;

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
    /// The file isn't a document saved from `upstroke capacity --windows`.
    #[error("the saved windows file isn't a document saved from `upstroke capacity --windows`")]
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
        pools: shown(&config.pools, &gathered, options.names, now),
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
        .filter(|entry| !specs.iter().any(|spec| belongs(entry, spec)))
        .count();
    WindowsFile {
        login: Login::AssumedSame,
        unmatched_pools,
    }
}

/// Whether an entry of the saved document belongs to the pool: the same name and agent, a pool
/// metered by windows, and the pool's account kind, which an entry that wasn't read doesn't have.
fn belongs(entry: &PoolWindows, spec: &PoolSpec) -> bool {
    let same_account = match entry.state {
        PoolWindowsState::Read => entry.account == Some(spec.account_kind()),
        PoolWindowsState::Unavailable | PoolWindowsState::NotAsked => true,
    };
    entry.pool == spec.name
        && entry.agent == spec.agent
        && spec.kind == PoolKind::SubscriptionWindow
        && same_account
}

fn shown(
    configured: &[crate::capacity::Pool],
    gathered: &Gathered,
    names: bool,
    now: u64,
) -> Vec<Pool> {
    let estimates = crate::capacity::estimate_gathered(configured, gathered);
    let mut specs: Vec<PoolSpec> = configured.iter().map(pool_spec).collect();
    let limits = recorded_limits(&specs, &gathered.observations.exhausted);
    for spec in &mut specs {
        spec.held = limits.contains_key(&spec.account_slot());
    }
    let mut pools: Vec<Pool> = Vec::with_capacity(configured.len());
    let mut accounts: Vec<AccountSlot> = Vec::with_capacity(configured.len());
    for ((pool, estimate), spec) in configured.iter().zip(&estimates).zip(&specs) {
        let agent = crate::agent::by_id(&pool.agent).map(|adapter| adapter.id());
        let account = spec.account_slot();
        let number = 1 + pools.iter().filter(|other| other.agent == agent).count();
        let same_account_as = pools
            .iter()
            .zip(&accounts)
            .find(|(other, slot)| other.agent == agent && **slot == account)
            .map(|(first, _)| first.number);
        let figure = match limits.get(&account) {
            Some(resets) => recorded_limit(resets, now),
            None => estimated(pool, estimate, gathered, now),
        };
        pools.push(Pool {
            agent,
            number,
            name: names.then(|| pool.name.clone()),
            kind: pool.kind,
            same_account_as,
            reserve_percent: Percent::rounded_up(spec.reserve_bp),
            safety_margin_percent: Percent::rounded_up(basis_points(pool.safety_margin)),
            left: figure.left,
            resets_at: figure.resets_at,
            source: figure.source,
            measured_at: figure.measured_at,
            received_at: figure.received_at,
            windows: Vec::new(),
            left_out: Vec::new(),
        });
        accounts.push(account);
    }
    pools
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

/// What the estimate gives a pool that no recorded limit holds.
fn estimated(
    pool: &crate::capacity::Pool,
    estimate: &PoolEstimate,
    gathered: &Gathered,
    now: u64,
) -> Figure {
    if !pool.usable {
        return agent_not_known();
    }
    match estimate.remaining {
        Remaining::Unmetered => no_limit(),
        Remaining::AtMost(share) => {
            let reported = gathered.reported.get(&pool.name);
            let reported = reported.filter(|_| estimate.confidence == Confidence::Reported);
            at_most(share, reported, now)
        }
        // A limit the estimate sees is a recorded one, and that holds the pool before this.
        Remaining::Exhausted | Remaining::Unknown => unmeasured(pool),
    }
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
fn at_most(share: f64, reported: Option<&Reported>, now: u64) -> Figure {
    let left = Left::AtMost {
        percent: Percent::rounded_down(left_basis_points(share)),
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

/// A pool that nothing gives a figure for.
fn unmeasured(pool: &crate::capacity::Pool) -> Figure {
    let reason = if pool.usage.is_some() {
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
        reserve_bp: basis_points(pool.reserve),
        monthly_allowance_micros: None,
        monthly_spent_micros: None,
        usable: pool.usable,
        held: false,
    }
}

fn basis_points(share: f64) -> u32 {
    if share.is_finite() {
        // Clamping before scaling bounds the rounded value by BP_SCALE, so the cast loses nothing.
        (share.clamp(0.0, 1.0) * f64::from(BP_SCALE)).round() as u32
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
            "the saved windows file isn't a document saved from `upstroke capacity --windows`",
        ),
        (
            WindowsFileError::UnsupportedFormat,
            "the saved windows file is in a format this version doesn't read",
        ),
    ];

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
        ]
        .concat();
        let options = options_with(tree.path(), &pools);
        let snapshot = taken(&options);
        let percents: Vec<(u8, u8)> = pools_of(&snapshot).iter().map(shares_of).collect();
        assert_eq!(percents, [(20, 15), (11, 15), (7, 1), (0, 100)]);

        let mut warnings = Vec::new();
        let pools_path = options.pools_path.as_deref();
        let loaded = crate::config::load_for_report(None, tree.path(), pools_path, &mut warnings);
        let mut configured = loaded.expect("the pools file loads").pools;
        let odd = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, f64::NAN];
        for (pool, share) in configured.iter_mut().zip(odd) {
            pool.reserve = share;
            pool.safety_margin = share;
        }
        let kept = shown(&configured, &Gathered::default(), false, NOW);
        let whole: Vec<(u8, u8)> = kept.iter().map(shares_of).collect();
        assert_eq!(whole, [(100, 100); 4]);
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
    fn a_share_left_a_hair_under_a_whole_percent_still_counts_as_that_percent() {
        let percents: Vec<u8> = [0.619_999_9, 0.62, 0.619_9, 0.0, 1.0, 1.5, -0.1, f64::NAN]
            .into_iter()
            .map(|share| Percent::rounded_down(left_basis_points(share)).get())
            .collect();
        assert_eq!(percents, [62, 62, 61, 0, 100, 100, 0, 0]);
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
        let home = unmeasured(Some("claude-code"), 1, PoolKind::SubscriptionWindow);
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
        EventBody::PoolExhausted {
            task: "t-limit".to_owned(),
            data: PoolExhausted {
                pool: pool.to_owned(),
                agent: agent.to_owned(),
                reset_at: Some(reset_at.to_owned()),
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
}
