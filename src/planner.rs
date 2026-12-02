//! Extended notes: `docs/internals/planner.md`

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

//! The contract between the planner and the agent it will ask for a plan: the
//! two marker lines the plan goes between, the limits the plan is held to, the
//! rules the prompt states and the judge of the reply enforces, and the visible
//! form in which a problem's text shows a character the judge refuses.

pub mod reply;
pub mod request;

/// The line that opens the plan in a reply.
pub const OPEN: &str = "=====UPSTROKE PLAN=====";
/// The line that closes the plan in a reply.
pub const CLOSE: &str = "=====END UPSTROKE PLAN=====";
/// The most bytes the plan between the two marker lines may hold.
pub const MAX_PLAN_BYTES: usize = 65_536;
/// The most bytes one line of the plan may hold.
pub const MAX_LINE_BYTES: usize = 1_000;
/// The most tasks a plan may hold.
pub const MAX_TASKS: usize = 40;
/// The most bytes a brief may hold.
pub const MAX_BRIEF_BYTES: usize = 65_536;

/// A rule the prompt states and the judge holds a reply to, in the order the
/// prompt lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    Markers,
    Size,
    Characters,
    Sections,
    Preamble,
    Assumptions,
    Count,
    Written,
    Reads,
    Acceptance,
    Graph,
}

impl Rule {
    /// Every rule, in the order the prompt lists them.
    pub const ALL: [Rule; 11] = [
        Rule::Markers,
        Rule::Size,
        Rule::Characters,
        Rule::Sections,
        Rule::Preamble,
        Rule::Assumptions,
        Rule::Count,
        Rule::Written,
        Rule::Reads,
        Rule::Acceptance,
        Rule::Graph,
    ];

    /// The rule as the prompt tells it to the agent: one line, ending with `.`.
    pub fn tells(self) -> &'static str {
        match self {
            Rule::Markers => {
                "Put the plan between two lines that hold exactly =====UPSTROKE PLAN===== and =====END UPSTROKE PLAN=====. Write each of those two lines once and nowhere else, not even in an example or a code block."
            }
            Rule::Size => {
                "The plan between the two lines is at most 65536 bytes, and no line of it is longer than 1000 bytes."
            }
            Rule::Characters => {
                "Use no control character but the line feed and the tab, no bidirectional control and no line or paragraph separator character. Write no numeric character reference such as &#10; and none of &NewLine;, &lrm; and &rlm;, anywhere, code included."
            }
            Rule::Sections => {
                "Every task is a section headed by a line that starts with ## or ###. Write no line made only of - characters, and no checklist item (a list item that starts with [ ], [x] or [X]) in any list, acceptance lists included. A numbered list under a task's heading is that task's steps, not tasks."
            }
            Rule::Preamble => {
                "Above the first task write only a title line that starts with \"# \", if you want one, and the assumptions."
            }
            Rule::Assumptions => {
                "Write the assumptions as a line that says Assumptions: followed directly by one \"- \" line for each assumption you made, or as the one line Assumptions: none. Each \"- \" line must be a list item with text in it as the reader reads it: not a rule such as - - -, and not a link definition or a comment alone."
            }
            Rule::Count => "Write at least one task and at most 40.",
            Rule::Written => {
                "Give every task an annotation, <!-- upstroke: ... -->, that states id=, kind= and depends=; for a task that depends on none, write depends= with no id after it. Write each id with only the lower-case letters a to z, the digits and the hyphen."
            }
            Rule::Reads => "Write only what the plan grammar below reads without a warning.",
            Rule::Acceptance => {
                "Give every task at least one acceptance criterion the reader reads, each of them one line as the reader reads it. A list is read as a task's criteria when it comes directly after a line that says Acceptance: and that line is a paragraph of its own, so leave a blank line above that line; a code block inside a criterion can make it more than one line, so write none there."
            }
            Rule::Graph => {
                "Use each id once, name only this plan's ids in depends=, make no cycle, and make a task that needs= an artifact depend, directly or through others, on the first task whose out= names it, unless the task is itself that first task."
            }
        }
    }
}

/// One problem the judge found in a reply; `text` is one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub rule: Rule,
    pub text: String,
}

/// Whether the judge refuses `c` in a plan: a control character other than the
/// line feed and the tab, a line or paragraph separator, or a bidirectional
/// control.
pub fn refused_character(c: char) -> bool {
    match c {
        '\n' | '\t' => false,
        '\u{2028}' | '\u{2029}' | '\u{61c}' | '\u{200e}' | '\u{200f}' => true,
        '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => true,
        _ => c.is_control(),
    }
}

/// `text` with every refused character, line feed and tab spelled out as
/// `<U+XXXX>`, so that a problem's text stays one line a person can read.
pub fn visible(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c == '\n' || c == '\t' || refused_character(c) {
            out.push_str(&format!("<U+{:04X}>", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_spells_out_every_refused_character_and_the_line_feed() {
        let listed = "\n\t\r\u{1b}\u{7f}\u{85}\u{2028}\u{2029}\u{61c}\u{200e}\u{200f}";
        let ranges = ('\u{202a}'..='\u{202e}').chain('\u{2066}'..='\u{2069}');
        for c in listed.chars().chain(ranges) {
            let shown = visible(&format!("a{c}b"));
            assert_eq!(shown, format!("a<U+{:04X}>b", c as u32));
            let hidden = shown.chars().any(|s| s == '\n' || refused_character(s));
            assert!(!hidden, "{c:?} is not spelled out: {shown:?}");
        }
        assert_eq!(visible("plain é text"), "plain é text");

        for (i, rule) in Rule::ALL.iter().enumerate() {
            assert!(!Rule::ALL[..i].contains(rule), "{rule:?} twice");
            let text = rule.tells();
            let one_line = !text.chars().any(|c| c == '\n' || refused_character(c));
            assert!(one_line && text.ends_with('.'), "{rule:?}: {text}");
        }
    }
}
