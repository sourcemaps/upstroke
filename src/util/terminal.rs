//! Text boundaries for terminal output. Each payload is assembled before
//! sanitation, and only the line builder appends layout newlines.
#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

fn needs_sanitizing(c: char) -> bool {
    c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')
}

/// One assembled line with line breaks and control characters made visible or
/// replaced by spaces. Clean text keeps its allocation. Persisted values are unchanged.
pub fn one_line(text: String) -> String {
    if !text.chars().any(needs_sanitizing) {
        return text;
    }
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\n' | '\r' | '\t' => out.push(' '),
            c if needs_sanitizing(c) => out.extend(c.escape_default()),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_line_builder_introduces_terminal_layout() {
        let mut lines = TerminalLines::default();
        lines.push(format_args!(
            "value: {}",
            "a\nb\r\t\u{b}\u{c}\u{1b}\u{1c}\u{1d}\u{1e}\u{85}\u{7f}"
        ));
        lines.push(format_args!("line\u{2028}separator"));
        lines.push(format_args!("paragraph\u{2029}separator"));
        lines.push(format_args!("second line: café"));
        assert_eq!(
            lines.into_string(),
            "value: a b  \\u{b}\\u{c}\\u{1b}\\u{1c}\\u{1d}\\u{1e}\\u{85}\\u{7f}\n\
             line\\u{2028}separator\n\
             paragraph\\u{2029}separator\n\
             second line: café\n"
        );
    }
}
