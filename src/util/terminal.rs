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
pub fn is_shell_safe_run_id(id: &str) -> bool {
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
pub fn resume_command(run_id: &str, suffix: &str) -> Option<String> {
    is_shell_safe_run_id(run_id).then(|| format!("upstroke resume {run_id}{suffix}"))
}

/// Explanation printed in place of a copyable `upstroke resume` command when a
/// run id is not shell-safe. Control characters in `run_id` are sanitized.
#[must_use]
pub fn non_shell_safe_resume_note(run_id: &str) -> String {
    format!(
        "no copyable resume command printed: run id {} is not shell-safe; quote it for your \
         shell when calling upstroke resume",
        one_line(run_id.to_owned())
    )
}

/// Advice printed by `upstroke answer` when the run is not live.
#[must_use]
pub fn answer_resume_advice(run_id: &str) -> String {
    match resume_command(run_id, "") {
        Some(command) => format!("continue the run with:\n    {command}"),
        None => non_shell_safe_resume_note(run_id),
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
            "01ABCZT'JR'",
            "01ABC\"JR\"",
            "trial*",
            "trial?",
            "trial[1]",
            "-leading-dash",
            "--budget",
            ".hidden",
            "..",
            "a;b",
            "$(id)",
            "`id`",
            "$HOME",
            "%PATH%",
            "a\\b",
            "x\n\x1b[2Jy",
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
            let note = non_shell_safe_resume_note(unsafe_id);
            assert!(
                note.chars().all(|c| !c.is_control()),
                "note must sanitize control chars for {unsafe_id:?}: {note:?}"
            );
            assert!(
                !note.contains(&format!("upstroke resume {unsafe_id}")),
                "note must not embed raw resume command for {unsafe_id:?}: {note:?}"
            );
            assert_eq!(answer_resume_advice(unsafe_id), note);
        }
    }
}
