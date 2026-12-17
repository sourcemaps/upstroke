#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::{counts, cut, problems, refusal};
use crate::error::UpstrokeError;
use crate::ir::{Plan, Task};
use crate::planner::{Problem, Rule, refused_character, visible};
use crate::validate::graph::check_graph;

const ID_BYTES: usize = 64;

const DECODED_REFUSED: &str =
    "once the reader has decoded it; write that text without the character reference";

const CRITERION: &str = "acceptance criterion";

const LINE_BREAK_REFUSED: &str = concat!(
    "holds a line break in an acceptance criterion as the reader reads it; write each criterion ",
    "as one line, with no code block in it",
);

pub(super) fn read(plan: &str) -> Result<Plan, Vec<Problem>> {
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

fn said(text: &str) -> String {
    format!("the plan reader says: {}", visible(text))
}

pub(super) fn judge_read(plan: &Plan) -> Vec<Problem> {
    let steps: [fn(&Plan) -> Vec<Problem>; 3] = [decoded, acceptance, graph];
    for step in steps {
        let found = step(plan);
        if !found.is_empty() {
            return found;
        }
    }
    Vec::new()
}

pub(super) fn decoded(plan: &Plan) -> Vec<Problem> {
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

fn decoded_problem(n: usize, field: &str, c: char) -> String {
    let code = u32::from(c);
    format!("task {n} holds U+{code:04X} in its {field} {DECODED_REFUSED}")
}

fn line_break_problem(n: usize) -> String {
    format!("task {n} {LINE_BREAK_REFUSED}")
}

pub(super) fn acceptance(plan: &Plan) -> Vec<Problem> {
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

pub(super) fn graph(plan: &Plan) -> Vec<Problem> {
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

#[cfg(test)]
mod tests {
    use super::super::judge;
    use super::super::tests::{framed, framed_tasks, framed_with, good_plan, refused, task};
    use super::*;
    use crate::ir::TaskKind;

    const DECODED_TAIL: &str =
        "once the reader has decoded it; write that text without the character reference";
    const LINE_BREAK_TAIL: &str = concat!(
        "holds a line break in an acceptance criterion as the reader reads it; write each ",
        "criterion as one line, with no code block in it",
    );

    fn reader_says(text: &str) -> String {
        format!("the plan reader says: {text}")
    }

    fn decoded_at(n: usize, code: &str, field: &str) -> String {
        format!("task {n} holds U+{code} in its {field} {DECODED_TAIL}")
    }

    fn line_break_in(n: usize) -> String {
        format!("task {n} {LINE_BREAK_TAIL}")
    }

    fn told(rule: Rule, text: String) -> Problem {
        Problem { rule, text }
    }

    fn no_criterion(id: &str) -> String {
        format!("task \"{id}\" has no acceptance criterion")
    }

    fn read_good_plan() -> Plan {
        let plan = good_plan();
        let adapter = crate::plan::detect(&plan).expect("the good plan is markdown");
        adapter.parse(&plan).expect("the good plan is read")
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
}
