//! Text boundaries for terminal output. Each payload is assembled before
//! sanitation, and only the line builder appends layout newlines.
#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

/// One assembled line with control characters made visible or replaced by
/// spaces. Clean text keeps its allocation. Persisted values are unchanged.
pub fn one_line(text: String) -> String {
    if !text.chars().any(char::is_control) {
        return text;
    }
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\n' | '\r' | '\t' => out.push(' '),
            c if c.is_control() => out.extend(c.escape_default()),
            c => out.push(c),
        }
    }
    out
}

/// Owns a terminal report's layout. Callers supply one complete line at a
/// time; interpolated data cannot insert layout or terminal controls.
#[derive(Default)]
pub(crate) struct TerminalLines(String);

impl TerminalLines {
    pub(crate) fn push(&mut self, line: std::fmt::Arguments<'_>) {
        self.0.push_str(&one_line(line.to_string()));
        self.0.push('\n');
    }

    pub(crate) fn into_string(self) -> String {
        self.0
    }
}

/// Returns whether `id` can be pasted unquoted as a positional argument in
/// POSIX shells, PowerShell, and `cmd.exe` without word-splitting, globbing,
/// quote stripping, flag confusion, or control-character loss.
#[must_use]
pub(crate) fn is_shell_safe_run_id(id: &str) -> bool {
    let mut bytes = id.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    first.is_ascii_alphanumeric()
        && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// Builds a copyable `upstroke resume ...` command for `run_id` when the id is
/// shell-safe across POSIX and Windows shells, or `None` when printing a raw
/// command could split, expand, strip quotes, or reach another run.
///
/// `suffix` is empty or additional flags/placeholders starting with a space
/// (for example `" --budget <usd>"` or `" --amend <file>"`).
#[must_use]
pub(crate) fn resume_command(run_id: &str, suffix: &str) -> Option<String> {
    is_shell_safe_run_id(run_id).then(|| format!("upstroke resume {run_id}{suffix}"))
}

/// Formats a run id for display in headers preceding resume advice so Unicode
/// line/paragraph separators (`\u{2028}`, `\u{2029}`) cannot split a header row
/// in Unicode-aware readers before the resume refusal is printed.
#[must_use]
pub(crate) fn display_run_id(run_id: &str) -> std::borrow::Cow<'_, str> {
    if run_id.contains(['\u{2028}', '\u{2029}']) {
        std::borrow::Cow::Owned(format!("{run_id:?}"))
    } else {
        std::borrow::Cow::Borrowed(run_id)
    }
}

/// Explanation printed in place of a copyable `upstroke resume` command for a
/// legacy run whose id is not shell-safe. Uses Rust debug escaping (`{run_id:?}`)
/// so distinct ids (for example, tab versus space) remain distinguishable with
/// no control characters emitted.
#[must_use]
pub(crate) fn non_shell_safe_resume_note(run_id: &str) -> String {
    format!(
        "no copyable resume command printed: run id {run_id:?} is not shell-safe; look up the \
         exact directory name under .upstroke/runs/, check that it is unique ignoring ASCII case, \
         put any resume options before `--`, and pass that name as one literal argument without \
         shell expansion (or pass a shell-safe, unambiguous prefix, or invoke upstroke directly \
         with a non-cmd.exe argv call on Windows)"
    )
}

/// Explanation printed in place of a copyable `upstroke resume` command for a
/// schema-4 run whose id is not shell-safe (and therefore cannot be a canonical
/// 26-character ULID, which schema-4 resume requires).
#[must_use]
pub(crate) fn schema_4_non_shell_safe_resume_note(run_id: &str) -> String {
    format!(
        "no copyable resume command printed: run id {run_id:?} is not shell-safe and is not a \
         canonical 26-character ULID; schema-4 resume refuses non-ULID run ids"
    )
}

/// Advice printed by `upstroke answer` when the run is not live.
#[must_use]
pub fn answer_resume_advice(run_id: &str) -> String {
    match resume_command(run_id, "") {
        Some(command) => format!("continue the run with:\n    {command}"),
        None => format!(
            "no copyable resume command printed: run id {run_id:?} is not shell-safe (for a \
             legacy run, look up the exact directory name under .upstroke/runs/, check that it \
             is unique ignoring ASCII case, put any resume options before `--`, and pass that \
             name as one literal argument without shell expansion — or pass a shell-safe, \
             unambiguous prefix, or invoke upstroke directly with a non-cmd.exe argv call on \
             Windows; schema-4 resume refuses non-ULID run ids)"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_line_builder_introduces_terminal_layout() {
        let mut lines = TerminalLines::default();
        lines.push(format_args!("value: {}", "a\nb\r\t\u{1b}\u{85}\u{7f}"));
        lines.push(format_args!("second line"));
        assert_eq!(
            lines.into_string(),
            "value: a b  \\u{1b}\\u{85}\\u{7f}\nsecond line\n"
        );
    }

    #[test]
    fn resume_command_prints_only_shell_safe_run_ids() {
        for safe in [
            "01M9YM71NATSJN677AQHJCP23K",
            "run-1",
            "run_2.0",
            "trial2",
            "a",
        ] {
            assert!(is_shell_safe_run_id(safe), "{safe:?} should be shell-safe");
            assert_eq!(
                resume_command(safe, ""),
                Some(format!("upstroke resume {safe}"))
            );
            assert_eq!(
                resume_command(safe, " --budget <usd>"),
                Some(format!("upstroke resume {safe} --budget <usd>"))
            );
            assert_eq!(
                answer_resume_advice(safe),
                format!("continue the run with:\n    upstroke resume {safe}")
            );
        }

        for unsafe_id in [
            "",
            "review copy",
            "review\tcopy",
            "01ABCZT'JR'",
            "01ABC\"JR\"",
            "trial*",
            "trial?",
            "trial[1]",
            "-leading-dash",
            "--budget",
            "--help",
            ".hidden",
            "..",
            "a;b",
            "$(id)",
            "`id`",
            "$HOME",
            "trial%TAG%",
            "%PATH%",
            "a\\b",
            "x\n\x1b[2Jy",
            "x\u{2028}y",
            "x\u{2029}y",
            "caf\u{00e9}",
        ] {
            assert!(
                !is_shell_safe_run_id(unsafe_id),
                "{unsafe_id:?} must not be treated as shell-safe"
            );
            assert_eq!(resume_command(unsafe_id, ""), None, "{unsafe_id:?}");
            assert_eq!(
                resume_command(unsafe_id, " --budget <usd>"),
                None,
                "{unsafe_id:?}"
            );
            let legacy_note = non_shell_safe_resume_note(unsafe_id);
            let schema_4_note = schema_4_non_shell_safe_resume_note(unsafe_id);
            let answer_note = answer_resume_advice(unsafe_id);
            for note in [&legacy_note, &schema_4_note, &answer_note] {
                assert!(
                    note.chars()
                        .all(|c| !c.is_control() && c != '\u{2028}' && c != '\u{2029}'),
                    "note must sanitize control and Unicode line-break chars for {unsafe_id:?}: {note:?}"
                );
                assert!(
                    !note.contains(&format!("upstroke resume {unsafe_id}")),
                    "note must not embed raw resume command for {unsafe_id:?}: {note:?}"
                );
                assert!(
                    !note.contains("quote it for your shell") && !note.contains("single quotes"),
                    "note must not give blanket or apostrophe-breaking quoting advice: {note:?}"
                );
            }
            for note in [&legacy_note, &answer_note] {
                assert!(note.contains("before `--`"), "{note:?}");
                assert!(note.contains("ignoring ASCII case"), "{note:?}");
                assert!(note.contains("shell-safe, unambiguous prefix"), "{note:?}");
                assert!(note.contains("non-cmd.exe"), "{note:?}");
            }
            assert!(
                schema_4_note.contains("refuses non-ULID run ids"),
                "{schema_4_note:?}"
            );
            assert!(
                answer_note.contains("refuses non-ULID run ids"),
                "{answer_note:?}"
            );
        }

        // PR566-LOSSY-RESUME-ID: distinct ids differing only by tab vs space stay distinct.
        assert_ne!(
            non_shell_safe_resume_note("review\tcopy"),
            non_shell_safe_resume_note("review copy")
        );
        assert_ne!(
            schema_4_non_shell_safe_resume_note("review\tcopy"),
            schema_4_non_shell_safe_resume_note("review copy")
        );
        assert_ne!(
            answer_resume_advice("review\tcopy"),
            answer_resume_advice("review copy")
        );
    }
}
