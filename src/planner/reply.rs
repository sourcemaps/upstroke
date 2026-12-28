#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

mod parsed;
mod structure;
mod surface;

use self::parsed::{judge_read, read};
use self::structure::{above_first_task, sections, task_sections, written};
use self::surface::{characters, markers, size};
use crate::ir::TaskKind;
use crate::planner::{Problem, Rule};

const LISTED: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Accepted {
    pub text: String,
    pub tasks: Vec<(String, TaskKind)>,
    pub assumptions: usize,
}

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

fn cut(text: &str, most: usize) -> &str {
    (0..=text.len().min(most))
        .rev()
        .find_map(|end| text.get(..end))
        .unwrap_or_default()
}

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

fn refusal(rule: Rule, texts: Vec<String>) -> Result<(), Vec<Problem>> {
    if texts.is_empty() {
        Ok(())
    } else {
        Err(problems(rule, texts))
    }
}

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
    use super::parsed::{acceptance, decoded, graph};
    use super::*;
    use crate::plan::markdown::parse_edit_file;
    use crate::planner::{CLOSE, OPEN, refused_character};

    pub(super) const NO_ASSUMPTIONS_LINE: &str =
        "the plan states no assumptions above its first task";
    pub(super) const FORTY_ONE: &str = "the plan has 41 tasks; at most 40 are accepted";

    pub(super) fn framed(plan: &str) -> String {
        let end = if plan.is_empty() || plan.ends_with('\n') {
            ""
        } else {
            "\n"
        };
        format!("Here is the plan.\n{OPEN}\n{plan}{end}{CLOSE}\nThat is all.\n")
    }

    pub(super) fn good_plan() -> String {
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

    pub(super) fn texts_of(rule: Rule, reply: &str) -> Vec<String> {
        let problems = judge(reply).err().unwrap_or_default();
        problems
            .into_iter()
            .filter(|problem| problem.rule == rule)
            .map(|problem| problem.text)
            .collect()
    }

    pub(super) fn refused(reply: &str, rule: Rule, text: &str) {
        let problem = Problem {
            rule,
            text: text.to_owned(),
        };
        assert_eq!(judge(reply), Err(vec![problem]));
    }

    pub(super) fn framed_with(old: &str, new: &str) -> String {
        let plan = good_plan();
        assert_eq!(plan.matches(old).count(), 1, "{old}");
        framed(&plan.replace(old, new))
    }

    pub(super) fn task(id: &str, extra: &str) -> String {
        let annotation = format!("<!-- upstroke: id={id} kind=implement depends={extra} -->");
        format!("## Task {id}\n{annotation}\nDo {id}.\n\nAcceptance:\n- {id} is done\n\n")
    }

    pub(super) fn framed_tasks(tasks: &[String]) -> String {
        framed(&format!("Assumptions: none\n\n{}", tasks.concat()))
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
                budget_usd: None,
            };
            analyzed += 1;
            let analysis = analyze(&options).unwrap_or_else(|error| panic!("{name}: {error}"));
            let warnings = analysis.warnings;
            assert!(warnings.is_empty(), "{name}: {warnings:?}");
        }
        assert_eq!(analyzed, 7, "the texts given to analyze");
    }
}
