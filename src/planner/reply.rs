//! Extended notes: `docs/internals/planner/reply.md`

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

//! The judge of the agent's reply: it holds the reply to the rules the prompt
//! states, one step for each, in the prompt's order, and either accepts the
//! plan the reply holds or names every problem the first failing step found.

use crate::error::UpstrokeError;
use crate::ir::{Plan, Task, TaskKind};
use crate::plan::markdown::{
    EditSection, checklist_lines, parse_edit_file, preamble, text_item_lines,
};
use crate::planner::{
    CLOSE, MAX_LINE_BYTES, MAX_PLAN_BYTES, MAX_TASKS, OPEN, Problem, Rule, refused_character,
    visible,
};
use crate::validate::graph::check_graph;

/// The most problems of one kind a step names one by one; it counts the rest.
const LISTED: usize = 5;
/// The named character references the characters step refuses.
const NAMED_REFERENCES: [&str; 3] = ["&NewLine;", "&lrm;", "&rlm;"];
/// The most bytes of a character reference a problem quotes.
const QUOTED_BYTES: usize = 32;
/// The most bytes of a section's title a problem quotes.
const TITLE_BYTES: usize = 64;
/// The most bytes of a task's id a problem quotes.
const ID_BYTES: usize = 64;

/// What the characters step says after naming a refused character and its line.
const CHARACTER_REFUSED: &str =
    "no control, bidirectional or separator character is accepted but the line feed and the tab";

/// What the characters step says after quoting a refused character reference.
const REFERENCE_REFUSED: &str = concat!(
    "which is not accepted: write no numeric character reference and none of &NewLine;, ",
    "&lrm; and &rlm;",
);

/// What the sections step says after naming the line of a checklist item.
const CHECKLIST_REFUSED: &str =
    "is a checklist item ([ ] or [x] at the start of a list item); write the line without the box";

/// What the preamble step says after naming a line above the first task.
const NEITHER: &str = "is neither a title line nor part of the assumptions";

/// What the preamble step says when no line above the first task states the
/// assumptions.
const NO_ASSUMPTIONS: &str = "the plan states no assumptions above its first task";

/// What the preamble step says when no `- ` line directly follows the line
/// `Assumptions:`.
const NO_ITEM: &str = "the Assumptions: line is followed by no \"- \" line";

const ID_REFUSED: &str = concat!(
    "states an id that is not made only of the lower-case letters a to z, the digits and ",
    "the hyphen",
);

/// What the characters step on the read plan says after naming a character and
/// the field of the task that holds it.
const DECODED_REFUSED: &str =
    "once the reader has decoded it; write that text without the character reference";

const CRITERION: &str = "acceptance criterion";

const LINE_BREAK_REFUSED: &str = concat!(
    "holds a line break in an acceptance criterion as the reader reads it; write each criterion ",
    "as one line, with no code block in it",
);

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
    let plan = markers(reply)?;
    let plan = size(plan)?;
    characters(&plan)?;
    sections(&plan)?;
    let edit = task_sections(&plan)?;
    let assumptions = above_first_task(&plan)?;
    written(&edit)?;
    let parsed = read(&plan)?;
    let found = judge_read(&parsed);
    if !found.is_empty() {
        return Err(found);
    }
    let tasks = parsed
        .tasks
        .iter()
        .map(|task| (task.id.as_str().to_owned(), task.kind))
        .collect();
    Ok(Accepted {
        text: plan,
        tasks,
        assumptions,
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
        counts::line();
        let text = match line.strip_suffix('\n') {
            Some(ended) => ended.strip_suffix('\r').unwrap_or(ended),
            None => line,
        };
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
    let Some(plan) = reply.get(plan_start..plan_end) else {
        let text = "the closing marker line comes before the opening one";
        return Err(problems(Rule::Markers, vec![text.to_owned()]));
    };
    Ok(plan)
}

/// Step 2, the size: the plan is at most `MAX_PLAN_BYTES` bytes, and no line of
/// it is over `MAX_LINE_BYTES`; the first five longer lines are named.
fn size(plan: &str) -> Result<String, Vec<Problem>> {
    let n = plan.len() - plan.matches("\r\n").count();
    if n > MAX_PLAN_BYTES {
        let most = MAX_PLAN_BYTES;
        let text =
            format!("the plan between the marker lines is {n} bytes; at most {most} are accepted");
        return Err(problems(Rule::Size, vec![text]));
    }
    let plan = fold(plan);
    let long = plan
        .split('\n')
        .enumerate()
        .filter(|(_, line)| line.len() > MAX_LINE_BYTES);
    let texts = listed(long, "lines", |(index, line)| {
        let (n, bytes, most) = (index + 1, line.len(), MAX_LINE_BYTES);
        format!("line {n} of the plan is {bytes} bytes; at most {most} are accepted")
    });
    refusal(Rule::Size, texts)?;
    Ok(plan)
}

fn fold(plan: &str) -> String {
    counts::folded(plan.len());
    plan.replace("\r\n", "\n")
}

/// Step 3, the characters: no character `refused_character` refuses, and no
/// numeric character reference nor any of `NAMED_REFERENCES`, wherever it
/// stands, code included. One forward scan finds both kinds; the first five of
/// each are named, and the problems of both are returned together.
fn characters(plan: &str) -> Result<(), Vec<Problem>> {
    let (mut refused, mut references) = (Vec::new(), Vec::new());
    let mut line = 1;
    let mut chars = plan.chars();
    loop {
        let rest = chars.as_str();
        let Some(c) = chars.next() else { break };
        if c == '\n' {
            line += 1;
        } else if refused_character(c) {
            refused.push((line, c));
        } else if let Some(reference) = refused_reference(rest) {
            references.push((line, reference));
        }
    }
    let mut texts = listed(refused, "characters", character_problem);
    texts.extend(listed(references, "references", reference_problem));
    refusal(Rule::Characters, texts)
}

/// The character reference `text` starts with, if the characters step refuses
/// it: `&#`, one or more ASCII digits and `;`; `&#x` or `&#X`, one or more
/// hexadecimal digits and `;`; or one of `NAMED_REFERENCES`. It reads no further
/// than the reference's digits, so the scan that asks at each character stays
/// linear in the plan's length.
fn refused_reference(text: &str) -> Option<&str> {
    for name in NAMED_REFERENCES {
        if text.starts_with(name) {
            return Some(name);
        }
    }
    let (start, rest, is_digit): (usize, &[u8], fn(&u8) -> bool) = match text.as_bytes() {
        [b'&', b'#', b'x' | b'X', rest @ ..] => (3, rest, u8::is_ascii_hexdigit),
        [b'&', b'#', rest @ ..] => (2, rest, u8::is_ascii_digit),
        _ => return None,
    };
    let digits = rest.iter().copied().take_while(is_digit).count();
    if digits == 0 || rest.get(digits) != Some(&b';') {
        return None;
    }
    text.get(..=start + digits)
}

/// The characters step's problem for the refused character `c` on line `line`
/// of the plan.
fn character_problem((line, c): (usize, char)) -> String {
    let code = u32::from(c);
    format!("the plan holds U+{code:04X} at line {line}; {CHARACTER_REFUSED}")
}

/// The characters step's problem for the character reference `reference` on
/// line `line` of the plan, quoted as written and cut to `QUOTED_BYTES`.
fn reference_problem((line, reference): (usize, &str)) -> String {
    let quoted = visible(reference.get(..QUOTED_BYTES).unwrap_or(reference));
    let holds = format!("line {line} of the plan holds the character reference \"{quoted}\"");
    format!("{holds}, {REFERENCE_REFUSED}")
}

/// Step 4, the shape of the sections: no line made only of `-` characters,
/// which would underline the line above it into a heading, and no checklist
/// item where the reader's parser finds one, the first five named; the problems
/// of both are returned together.
fn sections(plan: &str) -> Result<(), Vec<Problem>> {
    let mut texts = Vec::new();
    for (index, line) in plan.split('\n').enumerate() {
        let dashes = line.trim_matches([' ', '\t']);
        if !dashes.is_empty() && dashes.bytes().all(|byte| byte == b'-') {
            let n = index + 1;
            let text = format!("line {n} of the plan is made only of - characters");
            texts.push(text);
        }
    }
    texts.extend(listed(checklist_lines(plan), "lines", checklist_problem));
    refusal(Rule::Sections, texts)
}

/// The sections step's problem for a checklist item on line `line` of the plan.
fn checklist_problem(line: usize) -> String {
    format!("line {line} of the plan {CHECKLIST_REFUSED}")
}

/// Step 5, the sections as the reader finds them in the edit file: at least
/// one, and at most `MAX_TASKS`. The edit file's warnings are not reported.
fn task_sections(plan: &str) -> Result<Vec<EditSection>, Vec<Problem>> {
    let sections = parse_edit_file(plan).sections;
    if sections.is_empty() {
        let text = "the plan has no section headed ## or ###";
        return Err(problems(Rule::Sections, vec![text.to_owned()]));
    }
    if sections.len() > MAX_TASKS {
        let (n, most) = (sections.len(), MAX_TASKS);
        let text = format!("the plan has {n} tasks; at most {most} are accepted");
        return Err(problems(Rule::Count, vec![text]));
    }
    Ok(sections)
}

/// Step 6, the text above the first task as `preamble` finds it: each line
/// blank, a title line, the line `Assumptions: none`, or the line
/// `Assumptions:` followed directly by the `- ` lines that are the
/// assumptions. One title line at most and one assumptions line exactly. The
/// number of assumptions, or the problems of both rules together.
fn above_first_task(plan: &str) -> Result<usize, Vec<Problem>> {
    let (mut titles, mut stated, mut assumptions) = (0, 0, 0);
    let mut text_items = text_item_lines(plan).into_iter().peekable();
    // The `- ` lines read so far under the `Assumptions:` line just above.
    let mut list: Option<usize> = None;
    let mut unlisted = false;
    let mut texts = Vec::new();
    for (index, line) in preamble(plan).split('\n').enumerate() {
        if let Some(items) = list.as_mut() {
            if line.starts_with("- ") {
                *items += 1;
                let n = index + 1;
                while text_items.next_if(|&item| item < n).is_some() {}
                if text_items.next_if_eq(&n).is_some() {
                    assumptions += 1;
                    continue;
                }
            } else {
                unlisted |= *items == 0;
                list = None;
            }
        }
        if line.trim_matches([' ', '\t']).is_empty() {
            continue;
        }
        if line.starts_with("# ") {
            titles += 1;
        } else if line == "Assumptions: none" {
            stated += 1;
        } else if line == "Assumptions:" {
            stated += 1;
            list = Some(0);
        } else {
            let n = index + 1;
            texts.push(format!("line {n}, above the first task, {NEITHER}"));
        }
    }
    unlisted |= list == Some(0);
    if titles > 1 {
        texts.push(format!(
            "the plan has {titles} title lines above its first task; at most one is accepted"
        ));
    }
    let mut said = Vec::new();
    if stated == 0 {
        said.push(NO_ASSUMPTIONS.to_owned());
    } else if stated > 1 {
        said.push(format!(
            "the plan holds {stated} Assumptions: lines above its first task; one is read"
        ));
    }
    if unlisted {
        said.push(NO_ITEM.to_owned());
    }
    let mut found = problems(Rule::Preamble, texts);
    found.extend(problems(Rule::Assumptions, said));
    if found.is_empty() {
        Ok(assumptions)
    } else {
        Err(found)
    }
}

/// Step 7, what each section states: an id, a kind the reader knows and
/// `depends=`, each problem naming the section by its title.
fn written(sections: &[EditSection]) -> Result<(), Vec<Problem>> {
    let mut texts = Vec::new();
    for section in sections {
        let written = &section.written;
        let title = visible(&section.title);
        let title = cut(&title, TITLE_BYTES);
        if written.id.is_none() {
            texts.push(format!("section \"{title}\" states no id="));
        }
        let id = written.id.as_deref().unwrap_or_default();
        if !id.bytes().all(is_id_byte) {
            texts.push(format!("section \"{title}\" {ID_REFUSED}"));
        }
        if written.kind.is_none() {
            texts.push(format!(
                "section \"{title}\" states no kind= the reader knows"
            ));
        }
        if written.depends.is_none() {
            texts.push(format!("section \"{title}\" states no depends="));
        }
    }
    refusal(Rule::Written, texts)
}

fn is_id_byte(byte: u8) -> bool {
    byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'
}

/// Step 8, the reads: the plan as the engine's reader parses it. Its error, and
/// each of its warnings, is a problem.
fn read(plan: &str) -> Result<Plan, Vec<Problem>> {
    counts::read();
    let reader = crate::plan::detect(plan);
    let (parsed, warnings) = match reader.and_then(|adapter| adapter.parse_with_warnings(plan)) {
        Ok(parsed) => (parsed.plan, parsed.warnings),
        Err(error) => return Err(problems(Rule::Reads, vec![said(&error.to_string())])),
    };
    let texts = warnings.iter().map(String::as_str).map(said).collect();
    refusal(Rule::Reads, texts)?;
    Ok(parsed)
}

/// The reads step's problem for `text`, which the plan reader said.
fn said(text: &str) -> String {
    format!("the plan reader says: {}", visible(text))
}

/// Steps 9 to 11, on the plan as the reader built it: the problems of the first
/// of them that finds any, or none.
fn judge_read(plan: &Plan) -> Vec<Problem> {
    let steps: [fn(&Plan) -> Vec<Problem>; 3] = [decoded, acceptance, graph];
    for step in steps {
        let found = step(plan);
        if !found.is_empty() {
            return found;
        }
    }
    Vec::new()
}

/// Step 9, the characters of the fields the reader built, which it may have
/// decoded from character references: each character `refused_character`
/// refuses, and each line feed, in a string of a task's fields.
fn decoded(plan: &Plan) -> Vec<Problem> {
    let mut found = Vec::new();
    for (index, task) in plan.tasks.iter().enumerate() {
        let n = index + 1;
        let mut broken = false;
        for (field, text) in fields(task) {
            for c in text.chars().filter(|&c| c == '\n' || refused_character(c)) {
                if c == '\n' && field == CRITERION {
                    if !broken {
                        found.push((Rule::Acceptance, line_break_problem(n)));
                    }
                    broken = true;
                } else {
                    found.push((Rule::Characters, decoded_problem(n, field, c)));
                }
            }
        }
    }
    found
        .into_iter()
        .map(|(rule, text)| Problem { rule, text })
        .collect()
}

/// Each string of the fields of `task` the reader built, with the name a
/// problem gives its field, in the order the characters step reads them.
fn fields(task: &Task) -> Vec<(&'static str, &str)> {
    let mut fields = vec![("id", task.id.as_str()), ("title", task.title.as_str())];
    for text in &task.acceptance {
        fields.push((CRITERION, text.as_str()));
    }
    for text in &task.path_hints {
        fields.push(("path hint", text.as_str()));
    }
    for id in &task.depends_on {
        fields.push(("dependency", id.as_str()));
    }
    for id in &task.artifacts_in {
        fields.push(("needed artifact", id.as_str()));
    }
    for id in &task.artifacts_out {
        fields.push(("made artifact", id.as_str()));
    }
    fields
}

/// The characters step's problem for the character `c` in the field `field`
/// of task `n` of the read plan.
fn decoded_problem(n: usize, field: &str, c: char) -> String {
    let code = u32::from(c);
    format!("task {n} holds U+{code:04X} in its {field} {DECODED_REFUSED}")
}

fn line_break_problem(n: usize) -> String {
    format!("task {n} {LINE_BREAK_REFUSED}")
}

/// Step 10, the acceptance: each task the reader built with no acceptance
/// criterion, named by its id cut to `ID_BYTES`.
fn acceptance(plan: &Plan) -> Vec<Problem> {
    let mut texts = Vec::new();
    for task in &plan.tasks {
        if task.acceptance.is_empty() {
            let id = visible(task.id.as_str());
            let id = cut(&id, ID_BYTES);
            texts.push(format!("task \"{id}\" has no acceptance criterion"));
        }
    }
    problems(Rule::Acceptance, texts)
}

/// Step 11, the graph: the validator's own check of the read plan. Each line
/// of its validation error, the text of any other error, and each warning it
/// adds is a problem.
fn graph(plan: &Plan) -> Vec<Problem> {
    let mut warnings = Vec::new();
    let mut texts = match check_graph(plan, &mut warnings) {
        Ok(()) => Vec::new(),
        Err(UpstrokeError::Validation(errors)) => errors.0,
        Err(error) => vec![error.to_string()],
    };
    texts.extend(warnings);
    let texts = texts.iter().map(String::as_str).map(visible).collect();
    problems(Rule::Graph, texts)
}

/// The longest prefix of `text` of at most `most` bytes that ends on a
/// character boundary.
fn cut(text: &str, most: usize) -> &str {
    (0..=text.len().min(most))
        .rev()
        .find_map(|end| text.get(..end))
        .unwrap_or_default()
}

/// The texts `text` gives for the first `LISTED` of `items`, then, when any are
/// left, one more that counts them: `and N more such <what>`.
fn listed<T>(
    items: impl IntoIterator<Item = T>,
    what: &str,
    text: impl FnMut(T) -> String,
) -> Vec<String> {
    let mut items = items.into_iter();
    let mut texts: Vec<String> = items.by_ref().take(LISTED).map(text).collect();
    let more = items.count();
    if more > 0 {
        texts.push(format!("and {more} more such {what}"));
    }
    texts
}

/// Nothing when `texts` is empty, else each of them as a problem of `rule`.
fn refusal(rule: Rule, texts: Vec<String>) -> Result<(), Vec<Problem>> {
    if texts.is_empty() {
        Ok(())
    } else {
        Err(problems(rule, texts))
    }
}

/// Each of `texts` as a problem of `rule`.
fn problems(rule: Rule, texts: Vec<String>) -> Vec<Problem> {
    texts
        .into_iter()
        .map(|text| Problem { rule, text })
        .collect()
}

#[cfg(not(test))]
mod counts {
    pub(super) fn line() {}

    pub(super) fn read() {}

    pub(super) fn folded(_bytes: usize) {}
}

#[cfg(test)]
mod counts {
    use std::cell::Cell;

    thread_local! {
        static LINES: Cell<usize> = const { Cell::new(0) };
        static READS: Cell<usize> = const { Cell::new(0) };
        static FOLDED: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn line() {
        LINES.set(LINES.get() + 1);
    }

    pub(super) fn read() {
        READS.set(READS.get() + 1);
    }

    pub(super) fn folded(bytes: usize) {
        FOLDED.set(FOLDED.get() + bytes);
    }

    pub(super) fn take_lines() -> usize {
        LINES.replace(0)
    }

    pub(super) fn take_reads() -> usize {
        READS.replace(0)
    }

    pub(super) fn take_folded() -> usize {
        FOLDED.replace(0)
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
    const NO_CONTROL: &str = concat!(
        "no control, bidirectional or separator character is accepted but the line feed ",
        "and the tab",
    );
    const NO_REFERENCE: &str = concat!(
        "which is not accepted: write no numeric character reference and none of &NewLine;, ",
        "&lrm; and &rlm;",
    );
    const NO_BOX: &str = concat!(
        "is a checklist item ([ ] or [x] at the start of a list item); write the line without ",
        "the box",
    );
    const NO_SECTION: &str = "the plan has no section headed ## or ###";
    const NEITHER_LINE: &str = "is neither a title line nor part of the assumptions";
    const TWO_TITLES: &str =
        "the plan has 2 title lines above its first task; at most one is accepted";
    const NO_ASSUMPTIONS_LINE: &str = "the plan states no assumptions above its first task";
    const TWO_ASSUMPTIONS_LINES: &str =
        "the plan holds 2 Assumptions: lines above its first task; one is read";
    const NO_DASH_LINE: &str = "the Assumptions: line is followed by no \"- \" line";
    const FORTY_ONE: &str = "the plan has 41 tasks; at most 40 are accepted";
    const DECODED_TAIL: &str =
        "once the reader has decoded it; write that text without the character reference";
    const ID_TAIL: &str = concat!(
        "states an id that is not made only of the lower-case letters a to z, the digits and ",
        "the hyphen",
    );
    const LINE_BREAK_TAIL: &str = concat!(
        "holds a line break in an acceptance criterion as the reader reads it; write each ",
        "criterion as one line, with no code block in it",
    );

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

    /// `good_plan()` with its one `old` replaced by `new`, framed.
    fn framed_with(old: &str, new: &str) -> String {
        let plan = good_plan();
        assert_eq!(plan.matches(old).count(), 1, "{old}");
        framed(&plan.replace(old, new))
    }

    /// The characters step's problem for the character `U+<code>` on line `n`.
    fn character_at(code: &str, n: usize) -> String {
        format!("the plan holds U+{code} at line {n}; {NO_CONTROL}")
    }

    /// The characters step's problem for the character reference `r` on line
    /// `n`.
    fn reference_at(r: &str, n: usize) -> String {
        format!("line {n} of the plan holds the character reference \"{r}\", {NO_REFERENCE}")
    }

    /// The sections step's problem for a line `n` made only of dashes.
    fn dashes_at(n: usize) -> String {
        format!("line {n} of the plan is made only of - characters")
    }

    /// The sections step's problem for a checklist item on line `n`.
    fn boxed_at(n: usize) -> String {
        format!("line {n} of the plan {NO_BOX}")
    }

    /// The preamble step's problem for line `n`, above the first task.
    fn neither_at(n: usize) -> String {
        format!("line {n}, above the first task, {NEITHER_LINE}")
    }

    /// The written step's problem for the section titled `title` that states
    /// no id.
    fn no_id(title: &str) -> String {
        format!("section \"{title}\" states no id=")
    }

    /// The written step's problem for the section titled `title` that states
    /// no kind the reader knows.
    fn no_kind(title: &str) -> String {
        format!("section \"{title}\" states no kind= the reader knows")
    }

    /// The written step's problem for the section titled `title` that states
    /// no `depends=`.
    fn no_depends(title: &str) -> String {
        format!("section \"{title}\" states no depends=")
    }

    fn bad_id(title: &str) -> String {
        format!("section \"{title}\" {ID_TAIL}")
    }

    /// A whole task with the id `id` that depends on none, its annotation
    /// ending with `extra`.
    fn task(id: &str, extra: &str) -> String {
        let annotation = format!("<!-- upstroke: id={id} kind=implement depends={extra} -->");
        format!("## Task {id}\n{annotation}\nDo {id}.\n\nAcceptance:\n- {id} is done\n\n")
    }

    /// `tasks` below the line `Assumptions: none`, framed.
    fn framed_tasks(tasks: &[String]) -> String {
        framed(&format!("Assumptions: none\n\n{}", tasks.concat()))
    }

    /// The reads step's problem for the reader's own `text`.
    fn reader_says(text: &str) -> String {
        format!("the plan reader says: {text}")
    }

    /// The characters step's problem on the read plan for the character
    /// `U+<code>` in the field `field` of task `n`.
    fn decoded_at(n: usize, code: &str, field: &str) -> String {
        format!("task {n} holds U+{code} in its {field} {DECODED_TAIL}")
    }

    fn line_break_in(n: usize) -> String {
        format!("task {n} {LINE_BREAK_TAIL}")
    }

    fn told(rule: Rule, text: String) -> Problem {
        Problem { rule, text }
    }

    /// The acceptance step's problem for the task `id`.
    fn no_criterion(id: &str) -> String {
        format!("task \"{id}\" has no acceptance criterion")
    }

    /// `good_plan()` as the plan reader reads it.
    fn read_good_plan() -> Plan {
        let plan = good_plan();
        let adapter = crate::plan::detect(&plan).expect("the good plan is markdown");
        adapter.parse(&plan).expect("the good plan is read")
    }

    fn every_step(plan: &str) -> Vec<Problem> {
        let mut found = size(plan).err().unwrap_or_default();
        found.extend(characters(plan).err().unwrap_or_default());
        found.extend(sections(plan).err().unwrap_or_default());
        found.extend(task_sections(plan).err().unwrap_or_default());
        found.extend(above_first_task(plan).err().unwrap_or_default());
        let edit = parse_edit_file(plan).sections;
        found.extend(written(&edit).err().unwrap_or_default());
        found.extend(read(plan).err().unwrap_or_default());
        let parsed = crate::plan::detect(plan)
            .and_then(|adapter| adapter.parse_with_warnings(plan))
            .expect("the reader builds a plan");
        found.extend(decoded(&parsed.plan));
        found.extend(acceptance(&parsed.plan));
        found.extend(graph(&parsed.plan));
        found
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
        counts::take_lines();
        assert!(judge(&reply).is_ok());
        assert_eq!(counts::take_lines(), reply.lines().count());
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

    #[test]
    fn a_carriage_return_ends_a_marker_line_only_with_its_line_feed() {
        let plan = good_plan();
        let crlf = framed(&plan).replace('\n', "\r\n");
        let accepted = judge(&crlf).expect("the reply is accepted");
        assert_eq!(accepted.text, plan);
        assert!(!accepted.text.contains('\r'));

        let body = plan.replace('\n', "\r\n");
        let two_returns = format!("Prose.\r\n{OPEN}\r\r\n{body}{CLOSE}\r\nProse.\r\n");
        refused(&two_returns, Rule::Markers, NO_OPEN);
        let no_line_feed = format!("Prose.\r\n{OPEN}\r\n{body}{CLOSE}\r");
        refused(&no_line_feed, Rule::Markers, NO_CLOSE);
    }

    #[test]
    fn a_crlf_plan_is_measured_after_its_line_ends_are_folded() {
        let mut plan = good_plan();
        let filler = format!("{}\n", "a".repeat(99));
        while plan.len() < MAX_PLAN_BYTES {
            plan.push_str(&filler);
        }
        plan.truncate(MAX_PLAN_BYTES - 1);
        plan.push('\n');
        let crlf = plan.replace('\n', "\r\n");
        assert!(crlf.len() > MAX_PLAN_BYTES);
        let folded = size(&crlf).expect("the plan is 65536 bytes once folded");
        assert_eq!(folded, plan);
        assert_eq!(folded.len(), 65_536);

        let over = format!("{crlf}a");
        counts::take_folded();
        let text = "the plan between the marker lines is 65537 bytes; at most 65536 are accepted";
        let expected = problems(Rule::Size, vec![text.to_owned()]);
        assert_eq!(size(&over), Err(expected));
        assert_eq!(counts::take_folded(), 0);
    }

    #[test]
    fn the_text_outside_the_marker_lines_is_never_copied() {
        let prose = "Prose.\r\n".repeat(1_048_576 / 8 + 1);
        assert!(prose.len() > 1_048_576);
        let plan = good_plan().replace('\n', "\r\n");
        let reply = format!("{prose}{OPEN}\r\n{plan}{CLOSE}\r\n{prose}");
        counts::take_folded();
        let accepted = judge(&reply).expect("the reply is accepted");
        assert_eq!(accepted.text, good_plan());
        assert_eq!(counts::take_folded(), plan.len());
    }

    #[test]
    fn a_control_bidirectional_or_separator_character_refuses_the_plan() {
        let cases = [
            ('\u{7}', "0007"),
            ('\u{2028}', "2028"),
            ('\u{202e}', "202E"),
            ('\u{2066}', "2066"),
        ];
        for (c, code) in cases {
            let reply = framed_with("Do the first thing.", &format!("Do the {c}first thing."));
            refused(&reply, Rule::Characters, &character_at(code, 7));
        }
        let tab = framed_with("Do the first thing.", "Do the\tfirst thing.");
        assert!(texts_of(Rule::Characters, &tab).is_empty());

        let bells = framed_with("Do the first thing.", "\u{7}\n".repeat(7).trim_end());
        let mut expected: Vec<String> = (7..12).map(|n| character_at("0007", n)).collect();
        expected.push("and 2 more such characters".to_owned());
        assert_eq!(texts_of(Rule::Characters, &bells), expected);
    }

    #[test]
    fn a_numeric_character_reference_or_one_of_the_three_named_ones_refuses_the_plan_wherever_it_is()
     {
        let body = |r: &str| framed_with("Do the first thing.", &format!("Do the {r} thing."));
        let references = [
            "&#x202e;",
            "&#X202E;",
            "&#39;",
            "&NewLine;",
            "&lrm;",
            "&rlm;",
        ];
        for r in references {
            refused(&body(r), Rule::Characters, &reference_at(r, 7));
        }
        let heading = framed_with("## The first task", "## A&#10;B");
        refused(&heading, Rule::Characters, &reference_at("&#10;", 5));
        let title = framed_with("## The second task", "## Title&#x2028;");
        refused(&title, Rule::Characters, &reference_at("&#x2028;", 12));
        let criterion = framed_with("- the first thing is done", "- the &#x202e; thing is done");
        refused(&criterion, Rule::Characters, &reference_at("&#x202e;", 10));
        let assumption = framed_with("Assumptions: none", "Assumptions:\n- an &#x202e; here");
        refused(&assumption, Rule::Characters, &reference_at("&#x202e;", 4));
        let fenced = framed_with("Do the first thing.", "Do it.\n\n```\n&#x202e;\n```");
        refused(&fenced, Rule::Characters, &reference_at("&#x202e;", 10));
        let annotation = framed_with("id=first kind", "id=first&#45; kind");
        refused(&annotation, Rule::Characters, &reference_at("&#45;", 6));

        let accepted = [
            "&amp;",
            "&lt;",
            "&Tab;",
            "&#;",
            "&#10 with no semicolon",
            "let r = &value;",
        ];
        for fine in accepted {
            let found = texts_of(Rule::Characters, &body(fine));
            assert!(found.is_empty(), "{fine}: {found:?}");
        }

        let seven: String = (1..8).map(|n| format!("&#{n}; ")).collect();
        let mut expected = Vec::new();
        for n in 1..6 {
            expected.push(reference_at(&format!("&#{n};"), 7));
        }
        expected.push("and 2 more such references".to_owned());
        assert_eq!(texts_of(Rule::Characters, &body(&seven)), expected);

        let long = format!("&#{};", "1".repeat(40));
        let quoted = &long[..32];
        refused(&body(&long), Rule::Characters, &reference_at(quoted, 7));

        let both = body("\u{7} &#10;");
        let expected = [character_at("0007", 7), reference_at("&#10;", 7)];
        assert_eq!(texts_of(Rule::Characters, &both), expected);
    }

    #[test]
    fn a_line_made_only_of_dashes_is_refused_so_no_heading_is_underlined() {
        for dashes in ["---", "  -- ", "-", "\t-\t"] {
            let reply = framed_with("Do the first thing.", &format!("Do it.\n{dashes}"));
            refused(&reply, Rule::Sections, &dashes_at(8));
        }
        let all = framed_with("Do the first thing.", "Do it.\n---\n  -- \n-");
        let expected = [dashes_at(8), dashes_at(9), dashes_at(10)];
        assert_eq!(texts_of(Rule::Sections, &all), expected);
        let words = framed_with("Do the first thing.", "Do it.\n-- and more");
        assert!(texts_of(Rule::Sections, &words).is_empty());
    }

    #[test]
    fn a_checklist_item_is_refused_wherever_the_readers_parser_finds_one() {
        let after_task = framed(&format!("{}\n- [ ] another task\n", good_plan()));
        refused(&after_task, Rule::Sections, &boxed_at(19));
        let assumption = framed_with("Assumptions: none", "Assumptions:\n- [ ] boxed");
        refused(&assumption, Rule::Sections, &boxed_at(4));
        let criterion = framed_with("- the first thing is done", "- [x] it is done");
        refused(&criterion, Rule::Sections, &boxed_at(10));

        let boxes = "- [ ] one\n- [x] two\n- [X] three\n".repeat(3);
        let mut expected: Vec<String> = (1..6).map(boxed_at).collect();
        expected.push("and 4 more such lines".to_owned());
        assert_eq!(texts_of(Rule::Sections, &framed(&boxes)), expected);

        let fenced = framed_with("Do the first thing.", "Do it.\n\n```\n- [ ] in code\n```");
        assert!(texts_of(Rule::Sections, &fenced).is_empty());

        // A numbered list under a task's heading is that task's text, so the
        // whole plan is accepted.
        let lines = [
            "Assumptions: none",
            "",
            "## The only task",
            "<!-- upstroke: id=only kind=implement depends= -->",
            "Do the only thing.",
            "",
            "Acceptance:",
            "- the only thing is done",
            "",
            "1. step one",
            "2. step two",
            "",
        ];
        let numbered = framed(&lines.join("\n"));
        assert!(texts_of(Rule::Sections, &numbered).is_empty());
        assert!(judge(&numbered).is_ok(), "{:?}", judge(&numbered).err());
    }

    #[test]
    fn a_numbered_plan_has_no_section_and_is_refused() {
        let plan = "Assumptions: none\n\n1. Do the first thing.\n2. Test the first thing.\n";
        refused(&framed(plan), Rule::Sections, NO_SECTION);
    }

    #[test]
    fn a_line_above_the_first_task_that_is_neither_title_nor_assumptions_is_refused() {
        let title = "# Two small tasks\n";
        let below_title = |lines: &str| framed_with(title, &format!("{title}{lines}\n"));
        let lines = [
            "1. Do it all.",
            "This plan does two things.",
            "<!-- a note -->",
            "- a plain item",
        ];
        for line in lines {
            refused(&below_title(line), Rule::Preamble, &neither_at(2));
        }
        let fence = problems(Rule::Preamble, vec![neither_at(2), neither_at(3)]);
        assert_eq!(judge(&below_title("```\n```")), Err(fence));
        let item = framed_with("Assumptions: none\n", "Assumptions: none\n- an item\n");
        refused(&item, Rule::Preamble, &neither_at(4));
        refused(&below_title("# Again"), Rule::Preamble, TWO_TITLES);
    }

    #[test]
    fn the_first_task_is_where_the_reader_puts_it() {
        let indented = framed_with("## The first task", "   ## The first task");
        let accepted = judge(&indented).expect("the indented heading is a task");
        let tasks = vec![
            ("first".to_owned(), TaskKind::Implement),
            ("second".to_owned(), TaskKind::Test),
        ];
        assert_eq!(accepted.tasks, tasks);

        // A line scan that takes the first unindented heading for the first
        // task would read the assumptions inside the indented one as above it.
        let inside = good_plan()
            .replace("Assumptions: none\n\n", "")
            .replace("## The first task", "   ## The first task")
            .replace("Do the first", "Assumptions: none\nDo the first");
        refused(&framed(&inside), Rule::Assumptions, NO_ASSUMPTIONS_LINE);
    }

    #[test]
    fn a_plan_with_no_assumptions_line_is_refused_and_assumptions_none_counts_zero() {
        let unstated = framed_with("Assumptions: none\n\n", "");
        refused(&unstated, Rule::Assumptions, NO_ASSUMPTIONS_LINE);
        let none = judge(&framed(&good_plan())).expect("the good plan is accepted");
        assert_eq!(none.assumptions, 0);
        let three = framed_with("Assumptions: none", "Assumptions:\n- a\n- b\n- c");
        let accepted = judge(&three).expect("three assumptions are accepted");
        assert_eq!(accepted.assumptions, 3);
        let unlisted = framed_with("Assumptions: none", "Assumptions:");
        refused(&unlisted, Rule::Assumptions, NO_DASH_LINE);

        let two_lines = "Assumptions: none\nAssumptions:\n- a";
        let two = framed_with("Assumptions: none", two_lines);
        refused(&two, Rule::Assumptions, TWO_ASSUMPTIONS_LINES);
        let apart = framed_with("Assumptions: none", "Assumptions:\n\n- a");
        let mut expected = problems(Rule::Preamble, vec![neither_at(5)]);
        expected.extend(problems(Rule::Assumptions, vec![NO_DASH_LINE.to_owned()]));
        assert_eq!(judge(&apart), Err(expected));
    }

    #[test]
    fn a_dash_line_under_assumptions_that_is_no_list_item_with_text_is_refused_and_not_counted() {
        for line in ["- - -", "- [topic]: /notes"] {
            let reply = framed_with("Assumptions: none", &format!("Assumptions:\n{line}"));
            refused(&reply, Rule::Preamble, &neither_at(4));
        }
        let between = framed_with("Assumptions: none", "Assumptions:\n- a\n- - -\n- b");
        refused(&between, Rule::Preamble, &neither_at(5));
        let two = framed_with("Assumptions: none", "Assumptions:\n- a\n- b");
        let accepted = judge(&two).expect("two plain items are accepted");
        assert_eq!(accepted.assumptions, 2);
    }

    #[test]
    fn forty_tasks_are_accepted_and_forty_one_are_refused_before_the_plan_reader_is_asked() {
        let forty: String = (0..40).map(|n| task(&format!("t{n}"), "")).collect();
        let reply = framed(&format!("Assumptions: none\n\n{forty}"));
        assert!(texts_of(Rule::Count, &reply).is_empty());
        let accepted = judge(&reply).expect("forty tasks are accepted");
        assert_eq!(accepted.tasks.len(), 40);

        let unknown = task("t40", " wibble=1");
        let reply = framed(&format!("Assumptions: none\n\n{forty}{unknown}"));
        counts::take_reads();
        refused(&reply, Rule::Count, FORTY_ONE);
        assert_eq!(counts::take_reads(), 0);
    }

    #[test]
    fn a_section_that_states_no_id_kind_or_depends_is_refused_by_name_before_the_plan_reader_is_asked()
     {
        let section = |title: &str, annotation: &str| {
            let comment = format!("<!-- upstroke: {annotation} -->");
            format!("## {title}\n{comment}\nDo it.\n\nAcceptance:\n- it is done\n\n")
        };
        let parts = [
            section("Without an id", "kind=implement depends="),
            section("Without a kind", "id=second depends="),
            section("Without depends", "id=third kind=test"),
        ];
        let reply = framed(&format!("Assumptions: none\n\n{}", parts.concat()));
        let expected = vec![
            no_id("Without an id"),
            no_kind("Without a kind"),
            no_depends("Without depends"),
        ];
        counts::take_reads();
        assert_eq!(judge(&reply), Err(problems(Rule::Written, expected)));
        assert_eq!(counts::take_reads(), 0);

        let empty_id = framed_with("id=first kind", "id= kind");
        refused(&empty_id, Rule::Written, &no_id("The first task"));
        assert_eq!(counts::take_reads(), 0);
        let wibble = framed_with("kind=implement", "kind=wibble");
        refused(&wibble, Rule::Written, &no_kind("The first task"));
        assert_eq!(counts::take_reads(), 0);

        let untitled = |title: &str| {
            let plan = good_plan().replace("The first task", title);
            framed(&plan.replace("id=first ", ""))
        };
        let long = "t".repeat(100);
        refused(&untitled(&long), Rule::Written, &no_id(&long[..64]));
        let accented = format!("{}é{}", "a".repeat(63), "b".repeat(35));
        assert_eq!(accented.len(), 100);
        let kept = "a".repeat(63);
        refused(&untitled(&accented), Rule::Written, &no_id(&kept));
        let tab = untitled("The\tfirst task");
        refused(&tab, Rule::Written, &no_id("The<U+0009>first task"));
        assert_eq!(counts::take_reads(), 0);
    }

    #[test]
    fn an_id_outside_the_alphabet_is_refused_before_the_plan_reader_is_asked() {
        counts::take_reads();
        for id in ["API_v2", "a_b", "Fix", "a.b"] {
            let reply = framed_tasks(&[task(id, "")]);
            refused(&reply, Rule::Written, &bad_id(&format!("Task {id}")));
        }
        let capital = framed_with("id=first kind=implement ", "id=First ");
        let expected = vec![bad_id("The first task"), no_kind("The first task")];
        assert_eq!(judge(&capital), Err(problems(Rule::Written, expected)));
        assert_eq!(counts::take_reads(), 0);

        let fine = framed_tasks(&[task("quiet-flag", ""), task("t40", "")]);
        let accepted = judge(&fine).expect("the ids are accepted");
        let tasks = vec![
            ("quiet-flag".to_owned(), TaskKind::Implement),
            ("t40".to_owned(), TaskKind::Implement),
        ];
        assert_eq!(accepted.tasks, tasks);

        let comma = framed_tasks(&[task("a", ""), task("b", ",")]);
        let accepted = judge(&comma).expect("depends=, is accepted");
        let adapter = crate::plan::detect(&accepted.text).expect("the plan is markdown");
        let plan = adapter.parse(&accepted.text).expect("the plan is read");
        let second = &plan.tasks[1];
        assert_eq!(second.id.as_str(), "b");
        assert!(second.depends_on.is_empty(), "{:?}", second.depends_on);
    }

    #[test]
    fn a_warning_of_the_plan_reader_refuses_the_plan() {
        let unknown = framed_with("depends= -->", "depends= wibble=1 -->");
        let said = "unknown annotation attribute `wibble` in section `The first task`; ignored";
        counts::take_reads();
        refused(&unknown, Rule::Reads, &reader_says(said));
        assert_eq!(counts::take_reads(), 1);

        let nowhere = framed_with("depends= -->", "depends= needs=nowhere -->");
        let said = "task `first` needs artifact `nowhere` that no task produces";
        refused(&nowhere, Rule::Reads, &reader_says(said));
    }

    #[test]
    fn a_refused_character_or_a_line_feed_in_a_field_the_reader_built_is_refused() {
        let good = read_good_plan();
        assert_eq!(judge_read(&good), Vec::<Problem>::new());

        let mut plan = good.clone();
        plan.tasks[0].title.push('\u{202e}');
        plan.tasks[1].acceptance[0].push('\n');
        plan.tasks[1].path_hints.push("src/\u{2028}.rs".to_owned());
        let expected = vec![
            told(Rule::Characters, decoded_at(1, "202E", "title")),
            told(Rule::Acceptance, line_break_in(2)),
            told(Rule::Characters, decoded_at(2, "2028", "path hint")),
        ];
        assert_eq!(judge_read(&plan), expected);

        let mut plan = good.clone();
        let second = &mut plan.tasks[1];
        second.id.0.push('\u{7}');
        second.depends_on[0].0.push('\u{2066}');
        second.artifacts_in.push("in\u{61c}".into());
        second.artifacts_out.push("out\u{200e}".into());
        let expected = vec![
            decoded_at(2, "0007", "id"),
            decoded_at(2, "2066", "dependency"),
            decoded_at(2, "061C", "needed artifact"),
            decoded_at(2, "200E", "made artifact"),
        ];
        assert_eq!(judge_read(&plan), problems(Rule::Characters, expected));

        let mut tab = good;
        tab.tasks[0].title = "The\tfirst task".to_owned();
        assert_eq!(judge_read(&tab), Vec::<Problem>::new());
    }

    #[test]
    fn a_code_block_in_a_criterion_is_a_line_break_under_the_acceptance_rule() {
        let lines = [
            "Assumptions: none",
            "",
            "## Check output",
            "<!-- upstroke: id=a kind=test depends= -->",
            "",
            "Acceptance:",
            "- Output matches:",
            "",
            "  ```text",
            "  first",
            "  second",
            "  ```",
            "",
        ];
        let reply = framed(&lines.join("\n"));
        refused(&reply, Rule::Acceptance, &line_break_in(1));

        let wrapped = framed_with("- the first thing is done", "- the first thing\n  is done");
        assert!(judge(&wrapped).is_ok(), "{:?}", judge(&wrapped).err());

        let mut plan = read_good_plan();
        let first = &mut plan.tasks[0];
        first.title.push('\n');
        first.acceptance[0].push_str("\n\n\u{7}");
        first.acceptance.push("one\ntwo".to_owned());
        let bell = decoded_at(1, "0007", "acceptance criterion");
        let expected = vec![
            told(Rule::Characters, decoded_at(1, "000A", "title")),
            told(Rule::Acceptance, line_break_in(1)),
            told(Rule::Characters, bell),
        ];
        assert_eq!(judge_read(&plan), expected);
    }

    #[test]
    fn a_task_with_no_acceptance_criterion_is_refused_by_id() {
        let bare = |id: &str| {
            let annotation = format!("<!-- upstroke: id={id} kind=implement depends= -->");
            format!("## Task {id}\n{annotation}\nDo {id}.\n\n")
        };
        let reply = framed_tasks(&[bare("one"), task("two", ""), bare("three")]);
        let expected = vec![no_criterion("one"), no_criterion("three")];
        assert_eq!(judge(&reply), Err(problems(Rule::Acceptance, expected)));

        let mut long = read_good_plan();
        long.tasks[0].id = crate::ir::TaskId("i".repeat(100));
        long.tasks[0].acceptance.clear();
        let expected = vec![no_criterion(&"i".repeat(64))];
        assert_eq!(judge_read(&long), problems(Rule::Acceptance, expected));
    }

    #[test]
    fn a_list_under_an_acceptance_line_that_is_no_paragraph_of_its_own_is_not_read() {
        let apart = task("a", "");
        let joined = apart.replace("Do a.\n\nAcceptance:", "Do a.\nAcceptance:");
        let reply = framed_tasks(&[joined]);
        refused(&reply, Rule::Acceptance, &no_criterion("a"));
        let reply = framed_tasks(&[apart]);
        assert!(judge(&reply).is_ok(), "{:?}", judge(&reply).err());

        let sentence = Rule::Acceptance.tells();
        let words = "leave a blank line above that line";
        assert!(sentence.contains(words), "{sentence}");
        let grammar = concat!(
            "then a blank line, a line Acceptance: and a \"- \" line for each ",
            "criterion.",
        );
        let prompt = crate::planner::request::prompt("b");
        assert!(prompt.contains(grammar), "{prompt}");
    }

    #[test]
    fn a_repeated_id_an_unknown_dependency_a_cycle_and_a_needed_artifact_with_no_path_to_its_maker_are_the_graph_checks_own_problems()
     {
        let repeated = framed_tasks(&[task("a", ""), task("a", "")]);
        let text = "duplicate task id `a` (2 tasks share it)";
        refused(&repeated, Rule::Graph, text);
        let unknown = framed_tasks(&[task("a", "ghost")]);
        let text = "task `a` depends on unknown id `ghost`";
        refused(&unknown, Rule::Graph, text);
        let cycle = framed_tasks(&[task("a", "b"), task("b", "a")]);
        refused(&cycle, Rule::Graph, "dependency cycle: a -> b -> a");

        let maker = task("a", " out=x");
        let unwired = framed_tasks(&[maker.clone(), task("b", " needs=x")]);
        let warning = concat!(
            "task `b` needs artifact `x` produced by `a` but does not depend on it ",
            "(directly or transitively)",
        );
        refused(&unwired, Rule::Graph, warning);

        let direct = framed_tasks(&[maker.clone(), task("b", "a needs=x")]);
        let accepted = judge(&direct).expect("b depends on a");
        let tasks = vec![
            ("a".to_owned(), TaskKind::Implement),
            ("b".to_owned(), TaskKind::Implement),
        ];
        assert_eq!(accepted.tasks, tasks);
        let through = framed_tasks(&[maker, task("c", "a"), task("b", "c needs=x")]);
        assert!(judge(&through).is_ok(), "{:?}", judge(&through).err());
    }

    #[test]
    fn a_task_that_makes_and_needs_one_artifact_is_accepted_and_the_rule_excepts_it() {
        let made = |id: &str| task(id, " out=x needs=x");
        let own = framed_tasks(&[made("a")]);
        let accepted = judge(&own).expect("a task may need what it makes");
        let tasks = vec![("a".to_owned(), TaskKind::Implement)];
        assert_eq!(accepted.tasks, tasks);

        let itself = framed_tasks(&[task("a", "a out=x needs=x")]);
        refused(&itself, Rule::Graph, "dependency cycle: a -> a");

        let both = framed_tasks(&[made("a"), made("b")]);
        let warning = concat!(
            "task `b` needs artifact `x` produced by `a` but does not depend on it ",
            "(directly or transitively)",
        );
        refused(&both, Rule::Graph, warning);

        let sentence = Rule::Graph.tells();
        let clause = "unless the task is itself that first task.";
        assert!(sentence.ends_with(clause), "{sentence}");
    }

    #[test]
    fn every_rule_has_one_reply_that_breaks_it_alone() {
        let first = "Do the first thing.";
        let forty_one: Vec<String> = (0..41).map(|n| task(&format!("t{n}"), "")).collect();
        let criteria = "Acceptance:\n- the first thing is done\n\n";
        for rule in Rule::ALL {
            let reply = match rule {
                Rule::Markers => format!("Prose.\n{OPEN}\n{}Prose.\n", good_plan()),
                Rule::Size => framed(&format!("{}{}\n", good_plan(), "b".repeat(1_001))),
                Rule::Characters => framed_with(first, "Do the \u{7}first thing."),
                Rule::Sections => framed_with(first, "Do it.\n\n---"),
                Rule::Preamble => framed(&format!("Some prose.\n{}", good_plan())),
                Rule::Assumptions => framed_with("Assumptions: none\n\n", ""),
                Rule::Count => framed_tasks(&forty_one),
                Rule::Written => framed_with("kind=implement ", ""),
                Rule::Reads => framed_with("depends= -->", "depends= wibble=1 -->"),
                Rule::Acceptance => framed_with(criteria, ""),
                Rule::Graph => framed_tasks(&[task("a", " out=x"), task("b", " needs=x")]),
            };
            let found = judge(&reply).err().unwrap_or_default();
            assert!(!found.is_empty(), "{rule:?}: the reply is accepted");
            let alone = found.iter().all(|problem| problem.rule == rule);
            assert!(alone, "{rule:?}: {found:?}");
            if rule == Rule::Markers {
                continue;
            }
            let plan = markers(&reply).expect("the reply holds one plan");
            let every = every_step(plan);
            let alone = every.iter().all(|problem| problem.rule == rule);
            assert!(alone && !every.is_empty(), "{rule:?}: {every:?}");
        }
    }

    #[test]
    fn a_reply_that_breaks_two_rules_is_told_of_the_earlier_step_alone() {
        let tasks: Vec<String> = (0..41).map(|n| task(&format!("t{n}"), "")).collect();
        refused(&framed(&tasks.concat()), Rule::Count, FORTY_ONE);
        let forty = framed(&tasks[..40].concat());
        refused(&forty, Rule::Assumptions, NO_ASSUMPTIONS_LINE);
    }

    #[test]
    fn every_problem_is_one_line_of_visible_text_whatever_the_reply_held() {
        let first = "Do the first thing.";
        let body = |c: char| framed_with(first, &format!("Do the {c}first thing."));
        let tabbed = good_plan().replace("## The first task", "## The\tfirst task");
        let untitled = framed(&tabbed.replace("id=first ", ""));
        let reference = framed_with("## The first task", "## A&#10;B");
        let warned = framed_with("depends= -->", "depends= wibble=1 -->");
        let cases = [
            (untitled, "\"The<U+0009>first task\""),
            (body('\u{1b}'), "U+001B"),
            (body('\u{2028}'), "U+2028"),
            (body('\u{202e}'), "U+202E"),
            (reference, "\"&#10;\""),
            (warned, "`wibble`"),
        ];
        let hidden = |c: char| c == '\n' || c == '\t' || refused_character(c);
        for (reply, named) in cases {
            let found = judge(&reply).err().unwrap_or_default();
            assert!(!found.is_empty(), "{named}: the reply is accepted");
            for problem in &found {
                let text = &problem.text;
                assert!(!text.chars().any(hidden), "{text:?}");
                assert!(text.contains(named), "{text:?} does not name {named}");
            }
        }
    }

    #[test]
    fn an_accepted_plan_passes_validates_plan_and_graph_steps_with_no_warning() {
        use crate::config::EngineLimits;
        use crate::validate::{ValidateOptions, analyze};
        use crate::workspace_manager::fixture::{scratch, write_file};

        let assumed = good_plan().replace("Assumptions: none", "Assumptions:\n- a\n- b");
        let untitled = good_plan().replace("# Two small tasks\n\n", "");
        let two = [
            task("first", ""),
            task("second", ""),
            task("third", "first,second"),
        ];
        let wired = [task("a", " out=x"), task("b", "a needs=x")];
        let unwired = [task("a", " out=x"), task("b", " needs=x")];
        let paths = "depends= paths=src/a.rs,src/b.rs -->";
        let steps = "Do these steps:\n\n1. Do one thing.\n2. Do another.";
        let three = format!("Assumptions: none\n\n{}", two.concat());
        let made = format!("Assumptions: none\n\n{}", wired.concat());
        let loose = format!("Assumptions: none\n\n{}", unwired.concat());
        let hinted = good_plan().replace("depends= -->", paths);
        let stepped = good_plan().replace("Do the first thing.", steps);
        let unknown = good_plan().replace("depends= -->", "depends= wibble=1 -->");
        let nowhere = good_plan().replace("depends= -->", "depends= needs=nowhere -->");
        // Each text's name, the text, and whether it is one of the good plans.
        // The last two are near misses the plan reader warns about.
        let plans = [
            ("the good plan", good_plan(), true),
            ("two assumptions", assumed, true),
            ("no title", untitled, true),
            ("a task on two others", three, true),
            ("an artifact made and needed", made, true),
            ("path hints", hinted, true),
            ("numbered steps", stepped, true),
            ("an artifact needed with no path to its maker", loose, false),
            ("an unknown attribute", unknown, false),
            ("an artifact no task makes", nowhere, false),
        ];
        let files = scratch("planner-accepted");
        let root = scratch("planner-config");
        let pools = files.path().join("pools.toml");
        write_file(&pools, b"# no pools\n");
        let mut analyzed = 0;
        for (n, (name, plan, good)) in plans.into_iter().enumerate() {
            let accepted = match judge(&framed(&plan)) {
                Ok(accepted) => accepted,
                Err(problems) => {
                    assert!(!good, "{name} is refused: {problems:?}");
                    continue;
                }
            };
            let plan_path = files.path().join(format!("plan-{n}.md"));
            write_file(&plan_path, accepted.text.as_bytes());
            let options = ValidateOptions {
                plan_path,
                config_path: None,
                config_root: root.path().to_path_buf(),
                pools_path: Some(pools.clone()),
                engine_limits: EngineLimits::Topology,
            };
            analyzed += 1;
            let analysis = analyze(&options).unwrap_or_else(|error| panic!("{name}: {error}"));
            let warnings = analysis.warnings;
            assert!(warnings.is_empty(), "{name}: {warnings:?}");
        }
        assert_eq!(analyzed, 7, "the texts given to analyze");
    }
}
