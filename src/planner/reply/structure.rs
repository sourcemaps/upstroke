#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::{cut, listed, problems, refusal};
use crate::plan::markdown::{
    EditSection, checklist_lines, parse_edit_file, preamble, text_item_lines,
};
use crate::planner::{MAX_TASKS, Problem, Rule, visible};

const TITLE_BYTES: usize = 64;

const CHECKLIST_REFUSED: &str =
    "is a checklist item ([ ] or [x] at the start of a list item); write the line without the box";

const NEITHER: &str = "is neither a title line nor part of the assumptions";

const NO_ASSUMPTIONS: &str = "the plan states no assumptions above its first task";

const NO_ITEM: &str = "the Assumptions: line is followed by no \"- \" line";

const ID_REFUSED: &str = concat!(
    "states an id that is not made only of the lower-case letters a to z, the digits and ",
    "the hyphen",
);

pub(super) fn sections(plan: &str) -> Result<(), Vec<Problem>> {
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

fn checklist_problem(line: usize) -> String {
    format!("line {line} of the plan {CHECKLIST_REFUSED}")
}

pub(super) fn task_sections(plan: &str) -> Result<Vec<EditSection>, Vec<Problem>> {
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

pub(super) fn above_first_task(plan: &str) -> Result<usize, Vec<Problem>> {
    let (mut titles, mut stated, mut assumptions) = (0, 0, 0);
    let mut text_items = text_item_lines(plan).into_iter().peekable();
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

pub(super) fn written(sections: &[EditSection]) -> Result<(), Vec<Problem>> {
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

#[cfg(test)]
mod tests {
    use super::super::tests::{
        FORTY_ONE, NO_ASSUMPTIONS_LINE, framed, framed_tasks, framed_with, good_plan, refused,
        task, texts_of,
    };
    use super::super::{counts, judge};
    use super::*;
    use crate::ir::TaskKind;

    const NO_BOX: &str = concat!(
        "is a checklist item ([ ] or [x] at the start of a list item); write the line without ",
        "the box",
    );
    const NO_SECTION: &str = "the plan has no section headed ## or ###";
    const NEITHER_LINE: &str = "is neither a title line nor part of the assumptions";
    const TWO_TITLES: &str =
        "the plan has 2 title lines above its first task; at most one is accepted";
    const TWO_ASSUMPTIONS_LINES: &str =
        "the plan holds 2 Assumptions: lines above its first task; one is read";
    const NO_DASH_LINE: &str = "the Assumptions: line is followed by no \"- \" line";
    const ID_TAIL: &str = concat!(
        "states an id that is not made only of the lower-case letters a to z, the digits and ",
        "the hyphen",
    );

    fn dashes_at(n: usize) -> String {
        format!("line {n} of the plan is made only of - characters")
    }

    fn boxed_at(n: usize) -> String {
        format!("line {n} of the plan {NO_BOX}")
    }

    fn neither_at(n: usize) -> String {
        format!("line {n}, above the first task, {NEITHER_LINE}")
    }

    fn no_id(title: &str) -> String {
        format!("section \"{title}\" states no id=")
    }

    fn no_kind(title: &str) -> String {
        format!("section \"{title}\" states no kind= the reader knows")
    }

    fn no_depends(title: &str) -> String {
        format!("section \"{title}\" states no depends=")
    }

    fn bad_id(title: &str) -> String {
        format!("section \"{title}\" {ID_TAIL}")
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
}
