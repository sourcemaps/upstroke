//! The snapshot as text for a person to read.

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::{Allowance, AllowanceGap, Grants, GrantsGap, Queue, QueueGap, Snapshot, Timestamp};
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
    allowance_section(&mut lines, &snapshot.allowance);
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

fn allowance_section(lines: &mut TerminalLines, allowance: &Allowance) {
    lines.push(format_args!("ALLOWANCE LEFT"));
    match allowance {
        Allowance::NotAvailable { reason } => {
            lines.push(format_args!("  {}", allowance_gap(reason)));
        }
    }
}

fn not_shown_section(lines: &mut TerminalLines, snapshot: &Snapshot) {
    lines.push(format_args!("NOT SHOWN"));
    match &snapshot.grants {
        Grants::NotAvailable { reason } => {
            lines.push(format_args!("  Capacity grants: {}", grants_gap(reason)));
        }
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

fn counted(count: usize, one: &str, many: &str) -> String {
    let noun = if count == 1 { one } else { many };
    format!("{count} {noun}")
}

fn utc_time(at: Timestamp) -> String {
    let text = at.to_string();
    text.replacen('T', " ", 1).replacen('Z', " UTC", 1)
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn missing_halves(queue: QueueGap, names_shown: bool, hidden_warnings: usize) -> Snapshot {
        Snapshot {
            schema: crate::overview::SCHEMA,
            upstroke_version: "0.1.0",
            taken_at: Timestamp::from_unix(1_797_948_191),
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
}
