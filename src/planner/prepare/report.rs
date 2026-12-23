#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::path::Path;

use super::Prepared;
use crate::planner::visible;

const LIMIT: &str = "Future limit: two calls within one 30-minute budget, including the probe\n";
const NOTHING: &str = "Nothing was asked, written, or spent.\n";

/// One line for each configuration warning, then the five lines of the report, each ending in a
/// line feed. Neither the brief nor the brief file's name is part of it.
pub(super) fn render(prepared: &Prepared) -> String {
    let mut text = String::new();
    for warning in prepared.warnings() {
        text.push_str(&format!("warning: {}\n", visible(warning)));
    }
    let binding = prepared.binding();
    let agent = visible(&binding.agent);
    let model = visible(&binding.model);
    let effort = prepared.effort();
    let pool = match prepared.pool() {
        Some(pool) => format!(", pool: {}", visible(pool)),
        None => String::new(),
    };
    text.push_str(&format!(
        "Prospective agent: {agent}, model: {model}, effort: {effort}{pool}\n"
    ));
    let prompt = prepared.prompt().len();
    let brief = prepared.brief_bytes();
    text.push_str(&format!("Prompt: {prompt} bytes, brief: {brief} bytes\n"));
    let output = printed(prepared.output());
    let parent = printed(prepared.parent());
    text.push_str(&format!(
        "Output “{output}” is absent, and parent “{parent}” exists\n"
    ));
    text.push_str(LIMIT);
    text.push_str(NOTHING);
    text
}

/// A path as the report prints it, from its native units: bytes on Unix.
#[cfg(unix)]
fn printed(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let bytes = path.as_os_str().as_bytes();
    encoded(bytes.iter().copied().map(u16::from), 2)
}

/// A path as the report prints it, from its native units: UTF-16 units on Windows, an unpaired
/// surrogate included.
#[cfg(windows)]
fn printed(path: &Path) -> String {
    use std::os::windows::ffi::OsStrExt;
    encoded(path.as_os_str().encode_wide(), 4)
}

/// Each printable ASCII unit (0x20 to 0x7E) other than `%` as it is, and every other unit as `%`
/// and exactly `width` uppercase hex digits, so that no path can break a line or read as another.
fn encoded(units: impl IntoIterator<Item = u16>, width: usize) -> String {
    let mut text = String::new();
    for unit in units {
        match u8::try_from(unit) {
            Ok(byte @ 0x20..=0x7E) if byte != b'%' => text.push(char::from(byte)),
            _ => text.push_str(&format!("%{unit:0width$X}")),
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::ir::Effort;
    use crate::planner::request;
    use crate::review::PassBinding;

    /// A prepared request built by hand, whose prompt holds a brief the report must not show.
    fn by_hand(pool: Option<&str>) -> Prepared {
        let brief = "Plan the secret work.";
        Prepared {
            output: PathBuf::from("/srv/my plans/100%/plan\n.md"),
            parent: PathBuf::from("/srv/my plans/100%"),
            prompt: request::prompt(brief),
            brief_bytes: brief.len(),
            warnings: vec!["first\nsecond".to_string(), "plain".to_string()],
            binding: PassBinding::new("codex", "gpt-6\tmini"),
            effort: Effort::High,
            pool: pool.map(str::to_string),
        }
    }

    /// The units that text from `encoded` stands for, read back with the same width.
    fn decoded(text: &str, width: usize) -> Vec<u16> {
        let mut units = Vec::new();
        let mut rest = text.as_bytes();
        while let Some((&first, tail)) = rest.split_first() {
            if first == b'%' {
                let (digits, after) = tail.split_at(width);
                let digits = std::str::from_utf8(digits).expect("ASCII digits");
                units.push(u16::from_str_radix(digits, 16).expect("a unit in hex"));
                rest = after;
            } else {
                units.push(u16::from(first));
                rest = tail;
            }
        }
        units
    }

    fn narrow(bytes: &[u8]) -> Vec<u16> {
        bytes.iter().copied().map(u16::from).collect()
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    #[test]
    fn the_report_is_five_lines_after_the_warnings() {
        let (percent, feed) = if cfg!(windows) {
            ("%0025", "%000A")
        } else {
            ("%25", "%0A")
        };
        let out = format!("/srv/my plans/100{percent}/plan{feed}.md");
        let dir = format!("/srv/my plans/100{percent}");
        let paths = format!("Output “{out}” is absent, and parent “{dir}” exists\n");
        let binding = "Prospective agent: codex, model: gpt-6<U+0009>mini, effort: high";
        let limit = "Future limit: two calls within one 30-minute budget, including the probe\n";
        let pools = [
            (None, ""),
            (Some("night\tshift"), ", pool: night<U+0009>shift"),
        ];
        for (pool, named) in pools {
            let prepared = by_hand(pool);
            let chosen = format!("{binding}{named}\n");
            let prompt = prepared.prompt().len();
            let sizes = format!("Prompt: {prompt} bytes, brief: 21 bytes\n");
            let expected: [&str; 7] = [
                "warning: first<U+000A>second\n",
                "warning: plain\n",
                &chosen,
                &sizes,
                &paths,
                limit,
                "Nothing was asked, written, or spent.\n",
            ];
            let text = prepared.report();
            let lines: Vec<&str> = text.split_inclusive('\n').collect();
            assert_eq!(lines, expected, "{text}");
            assert!(prepared.prompt().contains("secret"));
            assert!(!text.contains("secret"), "{text}");
        }
    }

    #[test]
    fn every_unit_outside_printable_ascii_is_encoded_and_decodes_back() {
        // Both ends of printable ASCII, the percent sign, a line feed, the units just outside
        // that range, the UTF-8 bytes of an accented letter, and the largest byte.
        let bytes = narrow(b"a ~%\n\x1f\x7f\xc3\xa9\xff");
        let narrow_text = "a ~%25%0A%1F%7F%C3%A9%FF";
        // The same in UTF-16, then a unit past Latin-1, an unpaired surrogate of each kind, and
        // the largest unit.
        let mut utf16 = wide("a ~%\n\u{1f}\u{7f}\u{e9}\u{2713}");
        utf16.extend([0xD800, 0x7A, 0xDC00, 0xFFFF]);
        let wide_text = "a ~%0025%000A%001F%007F%00E9%2713%D800z%DC00%FFFF";
        for (units, width, expected) in [(bytes, 2, narrow_text), (utf16, 4, wide_text)] {
            let text = encoded(units.iter().copied(), width);
            assert_eq!(text, expected);
            assert_eq!(decoded(&text, width), units);
        }

        // A path is printed from its native units, with no lossy step on the way.
        let typed = "/srv/100%/plan\n.md";
        let width = if cfg!(windows) { 4 } else { 2 };
        assert_eq!(decoded(&printed(Path::new(typed)), width), wide(typed));
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            let raw = std::ffi::OsStr::from_bytes(b"/srv/\xff%\n");
            assert_eq!(printed(Path::new(raw)), "/srv/%FF%25%0A");
        }
    }
}
