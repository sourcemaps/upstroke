//! The snapshot as text for a person to read.

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::fmt;

use super::{
    Allowance, AllowanceGap, Covers, Grants, GrantsGap, Left, LeftOut, LeftOutReason, Login,
    Percent, Pool, Pools, Queue, QueueGap, Snapshot, Source, Timestamp, UnknownReason, Window,
    WindowPeriod,
};
use crate::util::terminal::TerminalLines;

const SCOPE: &str = concat!(
    "This repository's runs and this machine's pools. ",
    "Nothing was started and no allowance was set aside.",
);

const NAMES_SHOWN: &str =
    "Names are shown: pool names, task ids and titles can identify an account.";

const NO_RUNS_FOLDER: &str = concat!(
    "No runs found here. Upstroke looks in the current directory only, ",
    "so run this where the run was started.",
);

const READ_HEADING: &str = "ALLOWANCE LEFT, at most, after each pool's reserve";

const MARGIN: &str =
    "Figures that don't come from a saved windows file also leave out the pool's safety margin.";

const EXHAUSTED: &str = "Exhaustion recorded. Current allowance unknown.";

const NO_USABLE_REPORT: &str = "no usable provider report. `upstroke capacity` says why";

const MINUTE: u64 = 60;

const HOUR: u64 = 60 * MINUTE;

const DAY: u64 = 24 * HOUR;

pub(super) fn render(snapshot: &Snapshot) -> String {
    let mut lines = TerminalLines::default();
    let taken = utc_time(snapshot.taken_at);
    lines.push(format_args!("Upstroke overview, taken {taken}"));
    lines.push(format_args!("{SCOPE}"));
    if snapshot.names_shown {
        lines.push(format_args!("{NAMES_SHOWN}"));
    }
    lines.push(format_args!(""));
    runs_section(&mut lines, &snapshot.queue);
    lines.push(format_args!(""));
    allowance_section(&mut lines, snapshot);
    lines.push(format_args!(""));
    not_shown_section(&mut lines, snapshot);
    lines.into_string()
}

fn runs_section(lines: &mut TerminalLines, queue: &Queue) {
    lines.push(format_args!("RUNS"));
    match queue {
        Queue::NotAvailable { reason } => {
            lines.push(format_args!("  {}", queue_gap(reason)));
        }
    }
}

fn allowance_section(lines: &mut TerminalLines, snapshot: &Snapshot) {
    match &snapshot.allowance {
        Allowance::NotAvailable { reason } => {
            lines.push(format_args!("ALLOWANCE LEFT"));
            lines.push(format_args!("  {}", allowance_gap(reason)));
        }
        Allowance::Read(pools) => pools_section(lines, pools, snapshot.taken_at),
    }
}

fn pools_section(lines: &mut TerminalLines, pools: &Pools, taken_at: Timestamp) {
    lines.push(format_args!("{READ_HEADING}"));
    if pools.pools.is_empty() {
        lines.push(format_args!("  No pools are set up."));
    } else if leaves_out_the_margin(&pools.pools) {
        lines.push(format_args!("  {MARGIN}"));
    }
    for pool in &pools.pools {
        pool_lines(lines, pool, taken_at);
    }
    if let Some(file) = &pools.windows_file {
        lines.push(format_args!("  {}", login_sentence(file.login)));
    }
}

fn pool_lines(lines: &mut TerminalLines, pool: &Pool, taken_at: Timestamp) {
    let label = pool_label(pool);
    let state = pool_state(pool, taken_at);
    lines.push(format_args!("  {label}: {state}"));
    for reading in &pool.windows {
        let window = window_line(reading, taken_at);
        lines.push(format_args!("    {window}"));
    }
    for reading in &pool.left_out {
        let left_out = left_out_line(reading);
        lines.push(format_args!("    {left_out}"));
    }
}

fn not_shown_section(lines: &mut TerminalLines, snapshot: &Snapshot) {
    lines.push(format_args!("NOT SHOWN"));
    match &snapshot.grants {
        Grants::NotAvailable { reason } => {
            lines.push(format_args!("  Capacity grants: {}", grants_gap(reason)));
        }
    }
    let entries = unmatched_entries(&snapshot.allowance);
    if entries > 0 {
        let noun = counted(entries, "entry", "entries");
        let verb = if entries == 1 { "matches" } else { "match" };
        lines.push(format_args!(
            "  {noun} in the saved windows file {verb} no pool set up here."
        ));
    }
    let warnings = snapshot.hidden_warnings;
    if warnings > 0 {
        let noun = counted(warnings, "warning", "warnings");
        let pronoun = if warnings == 1 { "it" } else { "them" };
        lines.push(format_args!(
            "  {noun} about your settings and usage records. `upstroke capacity` prints {pronoun}."
        ));
    }
    if !snapshot.names_shown {
        lines.push(format_args!(
            "  Pool names, task ids and titles: add --names."
        ));
    }
}

fn queue_gap(reason: &QueueGap) -> &'static str {
    match reason {
        QueueGap::NoRunsFolder => NO_RUNS_FOLDER,
        QueueGap::RunsFolderUnreadable => "Not shown: the runs folder can't be read.",
        QueueGap::NotReadByThisVersion => "Not shown: this version doesn't read runs yet.",
    }
}

fn allowance_gap(reason: &AllowanceGap) -> &'static str {
    match reason {
        AllowanceGap::SettingsRefused => {
            "Not shown: the settings can't be used. `upstroke capacity` says why."
        }
    }
}

fn grants_gap(reason: &GrantsGap) -> &'static str {
    match reason {
        GrantsGap::NoRunAsksYet => "no run asks the capacity handler yet.",
    }
}

fn login_sentence(login: Login) -> &'static str {
    match login {
        Login::AssumedSame => {
            "The saved windows file is assumed to come from the same logins as these pools."
        }
    }
}

fn unmatched_entries(allowance: &Allowance) -> usize {
    let windows_file = match allowance {
        Allowance::Read(pools) => pools.windows_file.as_ref(),
        Allowance::NotAvailable { .. } => None,
    };
    windows_file.map_or(0, |file| file.unmatched_pools)
}

fn leaves_out_the_margin(pools: &[Pool]) -> bool {
    pools.iter().any(|pool| from_an_estimate(pool.source))
}

fn from_an_estimate(source: Option<Source>) -> bool {
    match source {
        Some(Source::ProviderReport | Source::OwnSpend) => true,
        Some(Source::WindowsFile | Source::RunLog) | None => false,
    }
}

fn pool_label(pool: &Pool) -> String {
    let number = numbered(pool.agent, pool.number);
    let label = match &pool.name {
        Some(name) => format!("{number} {}", quoted(name)),
        None => number,
    };
    match pool.same_account_as {
        Some(first) => {
            let first = numbered(pool.agent, first);
            format!("{label} (same account as {first})")
        }
        None => label,
    }
}

fn numbered(agent: Option<&str>, number: usize) -> String {
    match agent {
        Some(agent) => format!("{agent} pool {number}"),
        None => format!("another agent, pool {number}"),
    }
}

fn quoted(value: &str) -> String {
    let mut out = String::from("\"");
    // `escape_debug` would also write an apostrophe as a code, though between double quotes it
    // needs none, so the pieces between apostrophes are escaped one by one.
    for (index, piece) in value.split('\'').enumerate() {
        if index > 0 {
            out.push('\'');
        }
        out.extend(piece.escape_debug());
    }
    out.push('"');
    out
}

fn pool_state(pool: &Pool, taken_at: Timestamp) -> String {
    match pool.left {
        Left::AtMost { percent } => {
            let share = share_left(percent);
            let from = origin(pool, taken_at);
            let until = resets(pool.resets_at);
            format!("{share}{from}{until}")
        }
        Left::UsedUp => match pool.resets_at {
            Some(reset) => format!("used up until {}", utc_time(reset)),
            None => "used up".to_owned(),
        },
        Left::NoLimit => "no limit".to_owned(),
        Left::Unknown { reason } => unknown_state(reason, pool.resets_at),
    }
}

fn share_left(percent: Percent) -> String {
    match percent.get() {
        0 => "under 1% left".to_owned(),
        share => format!("at most {share}% left"),
    }
}

fn origin(pool: &Pool, taken_at: Timestamp) -> String {
    let (measured, received) = (pool.measured_at, pool.received_at);
    match pool.source {
        Some(Source::WindowsFile) => measurement("measured", measured, received, taken_at),
        Some(Source::ProviderReport) => measurement("reported", measured, received, taken_at),
        Some(Source::OwnSpend) => ", from this month's recorded spend".to_owned(),
        Some(Source::RunLog) | None => String::new(),
    }
}

fn measurement(
    verb: &str,
    measured_at: Option<Timestamp>,
    received_at: Option<Timestamp>,
    taken_at: Timestamp,
) -> String {
    if let Some(measured) = measured_at {
        return format!(", {verb} {}", age(taken_at, measured));
    }
    match received_at {
        Some(received) => {
            let received = age(taken_at, received);
            format!(", received {received}, measurement age unknown")
        }
        None => ", measurement age unknown".to_owned(),
    }
}

fn resets(resets_at: Option<Timestamp>) -> String {
    match resets_at {
        Some(reset) => format!(", resets {}", utc_time(reset)),
        None => String::new(),
    }
}

fn unknown_state(reason: UnknownReason, resets_at: Option<Timestamp>) -> String {
    let words = match reason {
        UnknownReason::LimitWithoutReset => return exhausted(None),
        UnknownReason::LimitResetPassed => return exhausted(resets_at),
        UnknownReason::AgentNotKnown => "this version can't use its agent",
        UnknownReason::OnlyModelsMeasured => "only some of its models were measured",
        UnknownReason::NoUsableReport => NO_USABLE_REPORT,
        UnknownReason::NotMeasured => "nothing has measured it",
        UnknownReason::LeftOut(why) => left_out_words(why),
    };
    format!("unknown: {words}")
}

fn exhausted(resets_at: Option<Timestamp>) -> String {
    let sentence = match resets_at {
        Some(reset) => format!("Its recorded reset was {}.", utc_time(reset)),
        None => "No usable reset time was recorded.".to_owned(),
    };
    format!("{EXHAUSTED} {sentence}")
}

fn left_out_words(reason: LeftOutReason) -> &'static str {
    match reason {
        LeftOutReason::PoolNotRead => "the saved windows file has no reading for it",
        LeftOutReason::WindowNotRead => "the saved windows file couldn't read it",
        LeftOutReason::ReadingFromTheFuture => "its reading is dated in the future",
        LeftOutReason::ReadingTooOld => "its reading is more than 15 minutes old",
        LeftOutReason::WindowResetPassed => "its window has reset since the reading",
        LeftOutReason::ReadingNotUsable => "its reading can't be used",
    }
}

fn window_line(reading: &Window, taken_at: Timestamp) -> String {
    let place = window_name(reading.window, reading.covers);
    let used = reading.used_percent.get();
    let received = Some(reading.received_at);
    let from = measurement("measured", reading.measured_at, received, taken_at);
    let until = match reading.resets_at {
        Some(reset) => format!(", resets {}", utc_time(reset)),
        None => ", no reset time given".to_owned(),
    };
    format!("{place}: {used}% used{from}{until}")
}

fn left_out_line(reading: &LeftOut) -> String {
    let words = left_out_words(reading.reason);
    match reading.window.zip(reading.covers) {
        Some((period, covers)) => {
            let place = window_name(period, covers);
            format!("{place} left out: {words}")
        }
        None => format!("left out: {words}"),
    }
}

fn window_name(period: WindowPeriod, covers: Covers) -> String {
    let length = period_words(period);
    let models = covers_words(covers);
    format!("{length} window ({models})")
}

fn period_words(period: WindowPeriod) -> &'static str {
    match period {
        WindowPeriod::FiveHour => "five-hour",
        WindowPeriod::Week => "week",
    }
}

fn covers_words(covers: Covers) -> &'static str {
    match covers {
        Covers::Account => "whole account",
        Covers::GeminiModels => "Gemini models",
        Covers::OpusModels => "Opus models",
        Covers::SonnetModels => "Sonnet models",
        Covers::HaikuModels => "Haiku models",
        Covers::FableModels => "Fable models",
        Covers::ThirdPartyModels => "third-party models",
    }
}

fn age(taken_at: Timestamp, at: Timestamp) -> String {
    let Some(seconds) = taken_at.unix().checked_sub(at.unix()) else {
        return "at a time ahead of this clock".to_owned();
    };
    if seconds < MINUTE {
        "under a minute ago".to_owned()
    } else if seconds < HOUR {
        format!("{} min ago", seconds / MINUTE)
    } else if seconds < DAY {
        format!("{} h ago", seconds / HOUR)
    } else {
        format!("{} ago", counted(seconds / DAY, "day", "days"))
    }
}

fn counted<N: fmt::Display + PartialEq + From<u8>>(count: N, one: &str, many: &str) -> String {
    let noun = if count == N::from(1) { one } else { many };
    format!("{count} {noun}")
}

fn utc_time(at: Timestamp) -> String {
    let text = at.to_string();
    text.replacen('T', " ", 1).replacen('Z', " UTC", 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capacity::PoolKind;
    use crate::overview::WindowsFile;

    const TAKEN: u64 = 1_797_948_191;

    const LATER_RESET: u64 = 1_798_189_200;

    const SOON_RESET: u64 = 1_797_958_800;

    const PASSED_RESET: u64 = 1_797_411_600;

    const MISSING_HALVES: [&str; 13] = [
        "Upstroke overview, taken 2026-12-22 14:03:11 UTC",
        concat!(
            "This repository's runs and this machine's pools. ",
            "Nothing was started and no allowance was set aside.",
        ),
        "",
        "RUNS",
        "  Not shown: this version doesn't read runs yet.",
        "",
        "ALLOWANCE LEFT",
        "  Not shown: the settings can't be used. `upstroke capacity` says why.",
        "",
        "NOT SHOWN",
        "  Capacity grants: no run asks the capacity handler yet.",
        "  2 warnings about your settings and usage records. `upstroke capacity` prints them.",
        "  Pool names, task ids and titles: add --names.",
    ];

    const ALLOWANCE_MISSING: &str =
        "ALLOWANCE LEFT\n  Not shown: the settings can't be used. `upstroke capacity` says why.\n";

    const EVERY_FORM: [&str; 13] = [
        "ALLOWANCE LEFT, at most, after each pool's reserve",
        concat!(
            "  Figures that don't come from a saved windows file ",
            "also leave out the pool's safety margin.",
        ),
        concat!(
            "  claude-code pool 1: at most 62% left, measured 2 min ago, ",
            "resets 2026-12-25 09:00:00 UTC",
        ),
        "  claude-code pool 2: used up until 2026-12-22 17:00:00 UTC",
        concat!(
            "  claude-code pool 3 (same account as claude-code pool 2): ",
            "used up until 2026-12-22 17:00:00 UTC",
        ),
        "  codex pool 1: at most 40% left, received 2 min ago, measurement age unknown",
        "  codex pool 2: under 1% left, from this month's recorded spend",
        "  codex pool 3: at most 12% left, reported 3 h ago",
        concat!(
            "  codex pool 4: Exhaustion recorded. Current allowance unknown. ",
            "Its recorded reset was 2026-12-16 09:00:00 UTC.",
        ),
        concat!(
            "  codex pool 5: Exhaustion recorded. Current allowance unknown. ",
            "No usable reset time was recorded.",
        ),
        "  copilot pool 1: no limit",
        "  copilot pool 2: unknown: the saved windows file has no reading for it",
        "  another agent, pool 1: unknown: this version can't use its agent",
    ];

    const NAMES_LINE: &str =
        "Names are shown: pool names, task ids and titles can identify an account.";

    const WINDOW_FORMS: [&str; 6] = [
        "ALLOWANCE LEFT, at most, after each pool's reserve",
        concat!(
            "  claude-code pool 1 \"work\": at most 62% left, measured 2 min ago, ",
            "resets 2026-12-25 09:00:00 UTC",
        ),
        concat!(
            "    week window (whole account): 18% used, measured 2 min ago, ",
            "resets 2026-12-25 09:00:00 UTC",
        ),
        concat!(
            "    week window (Opus models): 40% used, received 2 min ago, ",
            "measurement age unknown, no reset time given",
        ),
        "    five-hour window (whole account) left out: its window has reset since the reading",
        "  The saved windows file is assumed to come from the same logins as these pools.",
    ];

    fn missing_halves(queue: QueueGap, names_shown: bool, hidden_warnings: usize) -> Snapshot {
        Snapshot {
            schema: crate::overview::SCHEMA,
            upstroke_version: "0.1.0",
            taken_at: Timestamp::from_unix(TAKEN),
            names_shown,
            queue: Queue::NotAvailable { reason: queue },
            allowance: Allowance::NotAvailable {
                reason: AllowanceGap::SettingsRefused,
            },
            grants: Grants::NotAvailable {
                reason: GrantsGap::NoRunAsksYet,
            },
            hidden_warnings,
        }
    }

    fn joined(lines: &[&str]) -> String {
        lines.iter().map(|line| format!("{line}\n")).collect()
    }

    fn with_pools(pools: Vec<Pool>) -> Snapshot {
        let mut snapshot = missing_halves(QueueGap::NotReadByThisVersion, false, 2);
        snapshot.allowance = Allowance::Read(Pools {
            pools,
            windows_file: None,
        });
        snapshot
    }

    fn named_with_file(pools: Vec<Pool>, unmatched_pools: usize) -> Snapshot {
        let mut snapshot = missing_halves(QueueGap::NotReadByThisVersion, true, 2);
        let windows_file = WindowsFile {
            login: Login::AssumedSame,
            unmatched_pools,
        };
        snapshot.allowance = Allowance::Read(Pools {
            pools,
            windows_file: Some(windows_file),
        });
        snapshot
    }

    fn with_allowance(section: &[&str]) -> String {
        let missing = joined(&MISSING_HALVES);
        assert!(missing.contains(ALLOWANCE_MISSING), "{missing}");
        missing.replacen(ALLOWANCE_MISSING, &joined(section), 1)
    }

    fn pool(agent: Option<&'static str>, number: usize, left: Left) -> Pool {
        Pool {
            agent,
            number,
            name: None,
            kind: PoolKind::SubscriptionWindow,
            same_account_as: None,
            reserve_percent: Percent::rounded_up(1_000),
            safety_margin_percent: Percent::rounded_up(1_500),
            left,
            resets_at: None,
            source: None,
            measured_at: None,
            received_at: None,
            windows: Vec::new(),
            left_out: Vec::new(),
        }
    }

    fn at_most(basis_points: u32) -> Left {
        Left::AtMost {
            percent: Percent::rounded_down(basis_points),
        }
    }

    fn unknown(reason: UnknownReason) -> Left {
        Left::Unknown { reason }
    }

    fn ago(seconds: u64) -> Timestamp {
        Timestamp::from_unix(TAKEN - seconds)
    }

    #[test]
    fn both_halves_missing_and_two_hidden_warnings_read_exactly_as_the_format_says() {
        let snapshot = missing_halves(QueueGap::NotReadByThisVersion, false, 2);
        assert_eq!(snapshot.to_text(), joined(&MISSING_HALVES));
    }

    #[test]
    fn each_other_reason_for_missing_runs_takes_the_place_of_the_runs_line() {
        let not_read = "  Not shown: this version doesn't read runs yet.";
        let no_folder = concat!(
            "  No runs found here. Upstroke looks in the current directory only, ",
            "so run this where the run was started.",
        );
        let unreadable = "  Not shown: the runs folder can't be read.";
        let reasons = [
            (QueueGap::NoRunsFolder, no_folder),
            (QueueGap::RunsFolderUnreadable, unreadable),
        ];
        for (reason, line) in reasons {
            let expected = joined(&MISSING_HALVES).replace(not_read, line);
            assert_eq!(missing_halves(reason, false, 2).to_text(), expected);
        }
    }

    #[test]
    fn with_names_shown_the_third_line_says_so_and_not_shown_leaves_out_the_names_line() {
        let names = "Names are shown: pool names, task ids and titles can identify an account.";
        let mut expected = MISSING_HALVES.to_vec();
        expected.retain(|line| !line.ends_with("add --names."));
        expected.insert(2, names);
        let text = missing_halves(QueueGap::NotReadByThisVersion, true, 2).to_text();
        assert_eq!(text, joined(&expected));
    }

    #[test]
    fn one_hidden_warning_is_counted_in_the_singular_and_none_leaves_the_line_out() {
        let one = missing_halves(QueueGap::NotReadByThisVersion, false, 1).to_text();
        let singular = joined(&MISSING_HALVES)
            .replace("2 warnings", "1 warning")
            .replace("prints them", "prints it");
        assert_eq!(one, singular);
        let none = missing_halves(QueueGap::NotReadByThisVersion, false, 0).to_text();
        let mut expected = MISSING_HALVES.to_vec();
        expected.retain(|line| !line.contains("warning"));
        assert_eq!(none, joined(&expected));
    }

    #[test]
    fn no_text_with_a_missing_half_says_that_nothing_could_start() {
        let reasons = [
            QueueGap::NoRunsFolder,
            QueueGap::RunsFolderUnreadable,
            QueueGap::NotReadByThisVersion,
        ];
        for reason in reasons {
            for names_shown in [false, true] {
                for hidden_warnings in 0..3 {
                    let snapshot = missing_halves(reason.clone(), names_shown, hidden_warnings);
                    let text = snapshot.to_text().to_lowercase();
                    assert!(!text.contains("could start"), "{text}");
                    assert!(!text.contains("no unfinished run"), "{text}");
                }
            }
        }
    }

    #[test]
    fn every_form_of_a_pool_line_reads_exactly_as_the_format_says() {
        let claude = Some("claude-code");
        let codex = Some("codex");
        let copilot = Some("copilot");
        let measured = Pool {
            resets_at: Some(Timestamp::from_unix(LATER_RESET)),
            source: Some(Source::WindowsFile),
            measured_at: Some(ago(120)),
            received_at: Some(ago(60)),
            ..pool(claude, 1, at_most(6_245))
        };
        let used_up = Pool {
            resets_at: Some(Timestamp::from_unix(SOON_RESET)),
            source: Some(Source::RunLog),
            ..pool(claude, 2, Left::UsedUp)
        };
        let same_account = Pool {
            number: 3,
            same_account_as: Some(2),
            ..used_up.clone()
        };
        let received = Pool {
            source: Some(Source::WindowsFile),
            received_at: Some(ago(120)),
            ..pool(codex, 1, at_most(4_000))
        };
        let spend = Pool {
            kind: PoolKind::Credits,
            source: Some(Source::OwnSpend),
            measured_at: Some(ago(0)),
            ..pool(codex, 2, at_most(99))
        };
        let reported = Pool {
            source: Some(Source::ProviderReport),
            measured_at: Some(ago(3 * HOUR + 125)),
            received_at: Some(ago(3 * HOUR + 125)),
            ..pool(codex, 3, at_most(1_250))
        };
        let reset_passed = Pool {
            resets_at: Some(Timestamp::from_unix(PASSED_RESET)),
            source: Some(Source::RunLog),
            ..pool(codex, 4, unknown(UnknownReason::LimitResetPassed))
        };
        let no_reset = Pool {
            source: Some(Source::RunLog),
            ..pool(codex, 5, unknown(UnknownReason::LimitWithoutReset))
        };
        let unmetered = Pool {
            kind: PoolKind::Unmetered,
            ..pool(copilot, 1, Left::NoLimit)
        };
        let not_read = unknown(UnknownReason::LeftOut(LeftOutReason::PoolNotRead));
        let pools = vec![
            measured,
            used_up,
            same_account,
            received,
            spend,
            reported,
            reset_passed,
            no_reset,
            unmetered,
            pool(copilot, 2, not_read),
            pool(None, 1, unknown(UnknownReason::AgentNotKnown)),
        ];
        assert_eq!(with_pools(pools).to_text(), with_allowance(&EVERY_FORM));
    }

    #[test]
    fn with_no_pools_set_up_the_allowance_section_says_so() {
        let section = [
            "ALLOWANCE LEFT, at most, after each pool's reserve",
            "  No pools are set up.",
        ];
        assert_eq!(with_pools(Vec::new()).to_text(), with_allowance(&section));
    }

    #[test]
    fn an_age_is_rounded_down_to_its_largest_unit_and_a_later_time_is_ahead_of_this_clock() {
        let taken = Timestamp::from_unix(TAKEN);
        let ages = [
            (0, "under a minute ago"),
            (59, "under a minute ago"),
            (60, "1 min ago"),
            (3_599, "59 min ago"),
            (3_600, "1 h ago"),
            (86_399, "23 h ago"),
            (86_400, "1 day ago"),
            (172_800, "2 days ago"),
        ];
        for (seconds, words) in ages {
            assert_eq!(age(taken, ago(seconds)), words, "{seconds} seconds");
        }
        let ahead = Timestamp::from_unix(TAKEN + 1);
        assert_eq!(age(taken, ahead), "at a time ahead of this clock");
    }

    #[test]
    fn a_named_pool_with_windows_and_a_saved_file_reads_exactly_as_the_format_says() {
        let later = Some(Timestamp::from_unix(LATER_RESET));
        let account = Window {
            window: WindowPeriod::Week,
            covers: Covers::Account,
            used_percent: Percent::rounded_up(1_800),
            resets_at: later,
            measured_at: Some(ago(120)),
            received_at: ago(60),
        };
        let opus = Window {
            window: WindowPeriod::Week,
            covers: Covers::OpusModels,
            used_percent: Percent::rounded_up(4_000),
            resets_at: None,
            measured_at: None,
            received_at: ago(120),
        };
        let reset_passed = LeftOut {
            window: Some(WindowPeriod::FiveHour),
            covers: Some(Covers::Account),
            reason: LeftOutReason::WindowResetPassed,
        };
        let work = Pool {
            name: Some("work".to_owned()),
            reserve_percent: Percent::rounded_up(2_000),
            resets_at: later,
            source: Some(Source::WindowsFile),
            measured_at: Some(ago(120)),
            received_at: Some(ago(60)),
            windows: vec![account, opus],
            left_out: vec![reset_passed],
            ..pool(Some("claude-code"), 1, at_most(6_200))
        };
        let mut whole = MISSING_HALVES.to_vec();
        whole.retain(|line| !line.ends_with("add --names."));
        whole.insert(2, NAMES_LINE);
        let names_shown = joined(&whole);
        assert!(names_shown.contains(ALLOWANCE_MISSING), "{names_shown}");
        let section = joined(&WINDOW_FORMS);
        let expected = names_shown.replacen(ALLOWANCE_MISSING, &section, 1);
        assert_eq!(named_with_file(vec![work], 0).to_text(), expected);
    }

    #[test]
    fn each_model_family_is_named_and_a_left_out_reading_with_no_window_says_only_why() {
        let families = [
            (Covers::Account, "whole account"),
            (Covers::GeminiModels, "Gemini models"),
            (Covers::OpusModels, "Opus models"),
            (Covers::SonnetModels, "Sonnet models"),
            (Covers::HaikuModels, "Haiku models"),
            (Covers::FableModels, "Fable models"),
            (Covers::ThirdPartyModels, "third-party models"),
        ];
        for (covers, words) in families {
            let left_out = LeftOut {
                window: Some(WindowPeriod::Week),
                covers: Some(covers),
                reason: LeftOutReason::ReadingNotUsable,
            };
            let expected = format!("week window ({words}) left out: its reading can't be used");
            assert_eq!(left_out_line(&left_out), expected);
        }
        let no_window = LeftOut {
            window: None,
            covers: None,
            reason: LeftOutReason::PoolNotRead,
        };
        let unread = Pool {
            left_out: vec![no_window],
            ..pool(Some("codex"), 1, unknown(UnknownReason::NotMeasured))
        };
        let text = with_pools(vec![unread]).to_text();
        let lines = [
            "  codex pool 1: unknown: nothing has measured it",
            "    left out: the saved windows file has no reading for it",
        ];
        assert!(text.contains(&joined(&lines)), "{text}");
    }

    #[test]
    fn no_control_invisible_separator_quote_or_backslash_in_a_name_reaches_the_text_raw() {
        let name = "a\u{1b}b\u{7}c\nd\u{202e}e\u{200b}f\u{2028}g\"h\\i";
        let codes = r#""a\u{1b}b\u{7}c\nd\u{202e}e\u{200b}f\u{2028}g\"h\\i""#;
        assert_eq!(quoted(name), codes);
        let named = Pool {
            name: Some(name.to_owned()),
            ..pool(Some("codex"), 1, Left::NoLimit)
        };
        let plain = Pool {
            name: Some("plain".to_owned()),
            ..named.clone()
        };
        let text = named_with_file(vec![named], 0).to_text();
        let line = format!("  codex pool 1 {codes}: no limit");
        assert!(text.lines().any(|each| each == line), "{text}");
        for raw in ['\u{1b}', '\u{7}', '\u{202e}', '\u{200b}', '\u{2028}'] {
            assert!(!text.contains(raw), "{raw:?} reached {text:?}");
        }
        let plain_text = named_with_file(vec![plain], 0).to_text();
        assert_eq!(text.lines().count(), plain_text.lines().count());
    }

    #[test]
    fn apostrophes_accents_and_curly_quotes_in_a_name_stand_unchanged_between_its_quotes() {
        let name = "na\u{ef}ve \u{2013} caf\u{e9}\u{2019}s \u{201c}x\u{201d} isn't";
        assert_eq!(quoted(name), format!("\"{name}\""));
        assert_eq!(quoted("'twas'"), "\"'twas'\"");
        let named = Pool {
            name: Some(name.to_owned()),
            ..pool(Some("codex"), 1, Left::NoLimit)
        };
        let text = named_with_file(vec![named], 0).to_text();
        let line = format!("  codex pool 1 \"{name}\": no limit\n");
        assert!(text.contains(&line), "{text}");
    }

    #[test]
    fn entries_of_the_saved_file_that_match_no_pool_are_counted_under_not_shown() {
        let grants = "  Capacity grants: no run asks the capacity handler yet.\n";
        let none = named_with_file(Vec::new(), 0).to_text();
        assert!(none.contains(grants), "{none}");
        assert!(!none.contains("no pool set up here"), "{none}");
        let one = "  1 entry in the saved windows file matches no pool set up here.";
        let two = "  2 entries in the saved windows file match no pool set up here.";
        for (unmatched, line) in [(1, one), (2, two)] {
            let expected = none.replacen(grants, &format!("{grants}{line}\n"), 1);
            let text = named_with_file(Vec::new(), unmatched).to_text();
            assert_eq!(text, expected);
        }
    }
}
