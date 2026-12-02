#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

//! The judge of the agent's reply: it holds the reply to the rules the prompt
//! states, one step for each, in the prompt's order, and either accepts the
//! plan the reply holds or names every problem the first failing step found.

use crate::ir::TaskKind;
use crate::planner::{CLOSE, MAX_LINE_BYTES, MAX_PLAN_BYTES, OPEN, Problem, Rule};

/// The most over-long lines the size step names one by one.
const LISTED_LINES: usize = 5;

/// A reply the judge accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Accepted {
    /// The plan: the text strictly between the two marker lines, its lines
    /// ended by line feeds alone.
    pub text: String,
    /// The id and kind of each task, in the plan's order.
    pub tasks: Vec<(String, TaskKind)>,
    /// How many assumptions the plan states.
    pub assumptions: usize,
}

/// Holds `reply` to the rules, one step after another: the plan it holds, or
/// every problem the first step that finds any found, each with its rule.
pub fn judge(reply: &str) -> Result<Accepted, Vec<Problem>> {
    let reply = reply.replace("\r\n", "\n");
    let plan = markers(&reply)?;
    size(plan)?;
    Ok(Accepted {
        text: plan.to_owned(),
        tasks: Vec::new(),
        assumptions: 0,
    })
}

/// Step 1, the marker lines: the plan, which is the text strictly between the
/// one line that is exactly `OPEN` and the one line after it that is exactly
/// `CLOSE`. A code fence exempts no line.
fn markers(reply: &str) -> Result<&str, Vec<Problem>> {
    let (mut opens, mut closes) = (0, 0);
    let (mut plan_start, mut plan_end) = (0, 0);
    let mut start = 0;
    for line in reply.split_inclusive('\n') {
        scanned::visit();
        let text = line.strip_suffix('\n').unwrap_or(line);
        if text == OPEN {
            opens += 1;
            plan_start = start + line.len();
        } else if text == CLOSE {
            closes += 1;
            plan_end = start;
        }
        start += line.len();
    }
    let mut texts = Vec::new();
    for (line, count) in [(OPEN, opens), (CLOSE, closes)] {
        let text = match count {
            0 => format!("the reply holds no line that is exactly {line}"),
            1 => continue,
            n => format!("the reply holds {n} lines that are exactly {line}; one is accepted"),
        };
        texts.push(text);
    }
    if !texts.is_empty() {
        return Err(problems(Rule::Markers, texts));
    }
    if plan_end < plan_start {
        let text = "the closing marker line comes before the opening one";
        return Err(problems(Rule::Markers, vec![text.to_owned()]));
    }
    Ok(&reply[plan_start..plan_end])
}

/// Step 2, the size: the plan is at most `MAX_PLAN_BYTES` bytes, and no line of
/// it is over `MAX_LINE_BYTES`; the first five longer lines are named.
fn size(plan: &str) -> Result<(), Vec<Problem>> {
    if plan.len() > MAX_PLAN_BYTES {
        let (n, most) = (plan.len(), MAX_PLAN_BYTES);
        let text =
            format!("the plan between the marker lines is {n} bytes; at most {most} are accepted");
        return Err(problems(Rule::Size, vec![text]));
    }
    let mut texts = Vec::new();
    let mut more = 0;
    for (index, line) in plan.split('\n').enumerate() {
        if line.len() <= MAX_LINE_BYTES {
            continue;
        }
        if texts.len() == LISTED_LINES {
            more += 1;
            continue;
        }
        let (n, bytes, most) = (index + 1, line.len(), MAX_LINE_BYTES);
        let text = format!("line {n} of the plan is {bytes} bytes; at most {most} are accepted");
        texts.push(text);
    }
    if more > 0 {
        texts.push(format!("and {more} more such lines"));
    }
    if texts.is_empty() {
        Ok(())
    } else {
        Err(problems(Rule::Size, texts))
    }
}

/// Each of `texts` as a problem of `rule`.
fn problems(rule: Rule, texts: Vec<String>) -> Vec<Problem> {
    texts
        .into_iter()
        .map(|text| Problem { rule, text })
        .collect()
}

/// The count of the lines the marker scan visits, kept in tests only.
#[cfg(not(test))]
mod scanned {
    /// Counts one line the marker scan visited: nothing outside tests.
    pub(super) fn visit() {}
}

/// The count of the lines the marker scan visits on this thread.
#[cfg(test)]
mod scanned {
    use std::cell::Cell;

    thread_local! {
        static LINES: Cell<usize> = const { Cell::new(0) };
    }

    /// Counts one line the marker scan visited.
    pub(super) fn visit() {
        LINES.set(LINES.get() + 1);
    }

    /// The lines counted since the last call, setting the count back to 0.
    pub(super) fn take() -> usize {
        LINES.replace(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NO_OPEN: &str = "the reply holds no line that is exactly =====UPSTROKE PLAN=====";
    const NO_CLOSE: &str = "the reply holds no line that is exactly =====END UPSTROKE PLAN=====";
    const TWO_OPENS: &str =
        "the reply holds 2 lines that are exactly =====UPSTROKE PLAN=====; one is accepted";
    const TWO_CLOSES: &str =
        "the reply holds 2 lines that are exactly =====END UPSTROKE PLAN=====; one is accepted";
    const CLOSE_FIRST: &str = "the closing marker line comes before the opening one";

    /// `plan` between the two marker lines, with a line of prose above them
    /// and one below, each line ending with a line feed.
    fn framed(plan: &str) -> String {
        let end = if plan.is_empty() || plan.ends_with('\n') {
            ""
        } else {
            "\n"
        };
        format!("Here is the plan.\n{OPEN}\n{plan}{end}{CLOSE}\nThat is all.\n")
    }

    /// A small whole plan that every step of the judge accepts.
    fn good_plan() -> String {
        let lines = [
            "# Two small tasks",
            "",
            "Assumptions: none",
            "",
            "## The first task",
            "<!-- upstroke: id=first kind=implement depends= -->",
            "Do the first thing.",
            "",
            "Acceptance:",
            "- the first thing is done",
            "",
            "## The second task",
            "<!-- upstroke: id=second kind=test depends=first -->",
            "Test the first thing.",
            "",
            "Acceptance:",
            "- the test passes",
            "",
        ];
        lines.join("\n")
    }

    /// The texts of the problems that carry `rule` when the judge refuses
    /// `reply`, and none when it accepts it.
    fn texts_of(rule: Rule, reply: &str) -> Vec<String> {
        let problems = judge(reply).err().unwrap_or_default();
        problems
            .into_iter()
            .filter(|problem| problem.rule == rule)
            .map(|problem| problem.text)
            .collect()
    }

    /// Asserts that the judge refuses `reply` with the one problem `text`, of
    /// `rule`.
    fn refused(reply: &str, rule: Rule, text: &str) {
        let problem = Problem {
            rule,
            text: text.to_owned(),
        };
        assert_eq!(judge(reply), Err(vec![problem]));
    }

    /// The size step's problem for line `number` of the plan when it holds
    /// 1,001 bytes.
    fn too_long(number: usize) -> String {
        format!("line {number} of the plan is 1001 bytes; at most 1000 are accepted")
    }

    #[test]
    fn a_reply_with_one_plan_between_the_two_marker_lines_is_accepted() {
        let plan = good_plan();
        let accepted = judge(&framed(&plan)).expect("the reply is accepted");
        assert_eq!(accepted.text, plan);
        assert!(!accepted.text.contains(OPEN));
        assert!(!accepted.text.contains(CLOSE));
    }

    #[test]
    fn no_opening_line_two_openings_and_a_closing_line_first_are_each_refused() {
        let plan = good_plan();
        let no_open = format!("Prose.\n{plan}{CLOSE}\nProse.\n");
        refused(&no_open, Rule::Markers, NO_OPEN);
        let no_close = format!("Prose.\n{OPEN}\n{plan}Prose.\n");
        refused(&no_close, Rule::Markers, NO_CLOSE);
        // The first opening line is followed by the prose, the second by the
        // plan: taking the first would accept a plan that holds a marker line.
        let two_opens = format!("{OPEN}\n{}", framed(&plan));
        refused(&two_opens, Rule::Markers, TWO_OPENS);
        let two_closes = format!("{}{CLOSE}\n", framed(&plan));
        refused(&two_closes, Rule::Markers, TWO_CLOSES);
        let close_first = format!("Prose.\n{CLOSE}\n{plan}{OPEN}\nProse.\n");
        refused(&close_first, Rule::Markers, CLOSE_FIRST);
    }

    #[test]
    fn a_marker_line_inside_a_code_fence_is_still_a_marker_line() {
        let plan = format!("{}```\n{CLOSE}\n```\n", good_plan());
        refused(&framed(&plan), Rule::Markers, TWO_CLOSES);
    }

    #[test]
    fn the_marker_scan_visits_each_line_of_a_megabyte_of_fences_once() {
        let fences = "```\n".repeat(1_048_576 / 4);
        let reply = format!("{fences}{}", framed(&good_plan()));
        assert!(reply.len() >= 1_048_576);
        scanned::take();
        assert!(judge(&reply).is_ok());
        assert_eq!(scanned::take(), reply.lines().count());
    }

    #[test]
    fn a_plan_over_65536_bytes_or_with_a_line_over_1000_bytes_is_refused_before_it_is_read() {
        let mut plan = good_plan();
        let filler = format!("{}\n", "a".repeat(99));
        while plan.len() < MAX_PLAN_BYTES {
            plan.push_str(&filler);
        }
        plan.truncate(MAX_PLAN_BYTES - 1);
        plan.push('\n');
        assert_eq!(plan.len(), 65_536);
        assert!(texts_of(Rule::Size, &framed(&plan)).is_empty());
        let over = format!("{plan}\n");
        let text = "the plan between the marker lines is 65537 bytes; at most 65536 are accepted";
        assert_eq!(texts_of(Rule::Size, &framed(&over)), [text]);

        let lines = good_plan().lines().count();
        let long = |bytes: usize| format!("{}{}\n", good_plan(), "b".repeat(bytes));
        assert!(texts_of(Rule::Size, &framed(&long(1_000))).is_empty());
        let found = texts_of(Rule::Size, &framed(&long(1_001)));
        assert_eq!(found, [too_long(lines + 1)]);

        let long_line = format!("{}\n", "c".repeat(1_001));
        let seven = format!("{}{}", good_plan(), long_line.repeat(7));
        let mut expected: Vec<String> = (lines + 1..lines + 6).map(too_long).collect();
        expected.push("and 2 more such lines".to_owned());
        assert_eq!(texts_of(Rule::Size, &framed(&seven)), expected);
    }

    #[test]
    fn a_crlf_plan_is_accepted_with_line_feeds_alone() {
        let reply = framed(&good_plan()).replace('\n', "\r\n");
        let accepted = judge(&reply).expect("the reply is accepted");
        assert_eq!(accepted.text, good_plan());
        assert!(!accepted.text.contains('\r'));
    }
}
