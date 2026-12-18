#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[test]
fn every_file_problem_is_reported_and_the_fold_is_not_asked() {
    let tree = crate::workspace_manager::fixture::scratch("amend-problems");
    let repo = tree.path();
    let parsed = crate::plan::markdown::MarkdownPlanAdapter
        .parse_with_warnings(&[PARSER, LEXER, CHECKS].concat())
        .expect("a plan with a task of two dependencies parses");
    assert_eq!(parsed.warnings, Vec::<String>::new());
    let run = Schema4Run::started_with(repo, RUN, parsed.plan);

    let not_a_task = "section `Print the tokens`: id=printer is not a task of this run";
    let rows = [
        (
            "warned.md",
            lexer_writing("wibble=frob"),
            "unknown annotation attribute `wibble` in section `Build the lexer`; ignored"
                .to_owned(),
        ),
        (
            "sectionless.md",
            "Tighten the lexer.\n\n- [ ] Build it\n- [ ] Check it\n".to_owned(),
            "the file has no section: each task to edit is a section of its own, naming its \
             task with id="
                .to_owned(),
        ),
        (
            "unnamed.md",
            "## Build the lexer\nTurn the source text into tokens.\n".to_owned(),
            "section `Build the lexer` names no task: its id= is missing or empty".to_owned(),
        ),
        ("unknown.md", PRINTER.to_owned(), not_a_task.to_owned()),
        (
            "kind.md",
            lexer_writing("kind=fix"),
            differs("kind", "fix", "implement"),
        ),
        (
            "tier.md",
            lexer_writing("tier=mid"),
            differs("tier", "mid", "frontier"),
        ),
        (
            "min.md",
            lexer_writing("min=small"),
            differs("min", "small", "mid"),
        ),
        (
            "depends.md",
            lexer_writing("depends=checks"),
            differs("depends", "[\"checks\"]", "[\"parser\"]"),
        ),
        (
            "needs.md",
            lexer_writing("needs=tokens"),
            differs("needs", "[\"tokens\"]", "[\"grammar\"]"),
        ),
        (
            "out.md",
            lexer_writing("out=grammar"),
            differs("out", "[\"grammar\"]", "[\"tokens\"]"),
        ),
    ];
    for (name, text, problem) in &rows {
        let file = repo.join(name);
        let dry = dry_run_of(repo, name, &[text.as_str()]);
        let render = dry.render();
        assert_eq!(render, not_an_edit(&run, &file, &[problem.as_str()]));
        assert!(!dry.admitted(), "{name}");
        assert!(!render.contains("would admit"), "{render}");
        assert!(!render.contains("would refuse"), "{render}");
    }

    let lexer_tier = lexer_writing("tier=mid");
    let two = dry_run_of(repo, "two.md", &[PRINTER, lexer_tier.as_str()]);
    let tier = differs("tier", "mid", "frontier");
    let problems = [not_a_task, tier.as_str()];
    assert_eq!(
        two.render(),
        not_an_edit(&run, &repo.join("two.md"), &problems)
    );
    assert!(!two.admitted());

    let restated = dry_run_of(repo, "restated.md", &[RESTATED_CHECKS]);
    let lines = ["would admit: 1 edit(s)", "  checks (task 2): body"];
    assert_eq!(restated.render(), expected(&run, &lines));
    assert!(restated.admitted());
}

#[test]
fn a_dry_run_prints_file_text_one_line_per_line() {
    let tree = crate::workspace_manager::fixture::scratch("amend-escapes");
    let repo = tree.path();
    let run = Schema4Run::started(repo, RUN);
    let titled = "## Build \u{1b}[31mthe&#13;lexer\nTurn the source text into tokens.\n\n";
    let named = "## Check the tokens\n\
        <!-- upstroke: id=\u{1b}[2Jlexer -->\n\
        Check each token.\n";
    let parsed = parse_edit_file(&[titled, named].concat());
    let read: Vec<(&str, Option<&str>)> = parsed
        .sections
        .iter()
        .map(|section| (section.title.as_str(), section.written.id.as_deref()))
        .collect();
    assert_eq!(
        read,
        [
            ("Build \u{1b}[31mthe\rlexer", None),
            ("Check the tokens", Some("\u{1b}[2Jlexer")),
        ]
    );

    let name = if cfg!(unix) {
        "escapes\tedit\nfile.md"
    } else {
        "escapes edit file.md"
    };
    let dry = dry_run_of(repo, name, &[titled, named]);
    let render = dry.render();
    assert!(!render.contains('\u{1b}'), "{render:?}");
    assert!(!render.contains('\r'), "{render:?}");
    assert_eq!(render.lines().count(), 5, "{render:?}");
    assert!(render.contains("escapes edit file.md\n"), "{render:?}");
    let problems = [
        "section `Build \\u{1b}[31mthe lexer` names no task: its id= is missing or empty",
        "section `Check the tokens`: id=\\u{1b}[2Jlexer is not a task of this run",
    ];
    let file = repo.join(name);
    assert_eq!(render, not_an_edit(&run, &file, &problems));
    assert!(!dry.admitted());
}

#[test]
fn a_differing_list_is_printed_name_by_name() {
    let tree = crate::workspace_manager::fixture::scratch("amend-lists");
    let repo = tree.path();
    let plan = "## Producer\n<!-- upstroke: id=a,b -->\n\n\
                ## Consumer\n<!-- upstroke: id=consumer -->\n";
    let parsed = crate::plan::markdown::MarkdownPlanAdapter
        .parse_with_warnings(plan)
        .expect("a plan whose producer's id holds a comma parses");
    let run = Schema4Run::started_with(repo, RUN, parsed.plan);

    let rows = [
        (
            "two-names.md",
            "## Changed consumer\n<!-- upstroke: id=consumer depends=a,b -->\n",
            "section `Changed consumer` (task consumer): depends=[\"a\", \"b\"] differs from \
             the run's depends=[\"a,b\"]; an edit changes only title, body, acceptance and \
             path hints",
        ),
        (
            "no-names.md",
            "## Changed consumer\n<!-- upstroke: id=consumer depends= -->\n",
            "section `Changed consumer` (task consumer): depends=[] differs from the run's \
             depends=[\"a,b\"]; an edit changes only title, body, acceptance and path hints",
        ),
        (
            "escaped-name.md",
            "## Changed consumer\n<!-- upstroke: id=consumer depends=q\"r\\s -->\n",
            "section `Changed consumer` (task consumer): depends=[\"q\\\"r\\\\s\"] differs \
             from the run's depends=[\"a,b\"]; an edit changes only title, body, acceptance \
             and path hints",
        ),
    ];
    for (name, text, problem) in rows {
        let dry = dry_run_of(repo, name, &[text]);
        assert_eq!(
            dry.render(),
            not_an_edit(&run, &repo.join(name), &[problem])
        );
        assert!(!dry.admitted(), "{name}");
    }
}

#[test]
fn a_dry_run_reports_a_needs_or_an_out_written_empty_over_a_tasks_names() {
    let tree = crate::workspace_manager::fixture::scratch("amend-empty-lists");
    let repo = tree.path();
    let run = Schema4Run::started(repo, RUN);

    let rows = [
        (
            "needs.md",
            lexer_writing("needs="),
            differs("needs", "[]", "[\"grammar\"]"),
        ),
        (
            "out.md",
            lexer_writing("out="),
            differs("out", "[]", "[\"tokens\"]"),
        ),
    ];
    for (name, text, problem) in &rows {
        let dry = dry_run_of(repo, name, &[text.as_str()]);
        assert_eq!(
            dry.render(),
            not_an_edit(&run, &repo.join(name), &[problem.as_str()]),
            "{name}"
        );
        assert!(!dry.admitted(), "{name}");
    }
}

#[test]
fn a_written_empty_list_matches_a_task_with_no_names_there() {
    let tree = crate::workspace_manager::fixture::scratch("amend-empty-matches");
    let repo = tree.path();
    let run = Schema4Run::started(repo, RUN);
    let written = REWORDED_DOCS.replacen("id=docs", "id=docs needs= out=", 1);
    let parsed = parse_edit_file(&written);
    let [section] = parsed.sections.as_slice() else {
        panic!("the edit is one section: {written}");
    };
    assert_eq!(section.written.needs, Some(Vec::new()), "{written}");
    assert_eq!(section.written.out, Some(Vec::new()), "{written}");

    let dry = dry_run_of(repo, "empty.md", &[written.as_str()]);
    let lines = ["would admit: 1 edit(s)", "  docs (task 2): body"];
    assert_eq!(dry.render(), expected(&run, &lines));
    assert!(dry.admitted());
}

#[test]
fn a_refused_value_is_reported_with_no_plan_default() {
    let tree = crate::workspace_manager::fixture::scratch("amend-refused-values");
    let repo = tree.path();
    let run = Schema4Run::started(repo, RUN);

    let text = "## Fix the parser\n\
                <!-- upstroke: id= kind=mistyped tier=mistyped min=mistyped -->\n";
    let dry = dry_run_of(repo, "mistyped.md", &[text]);
    let render = dry.render();
    let problems = [
        "empty id in section `Fix the parser`; an edit derives no id from the title",
        "unknown kind `mistyped` in section `Fix the parser`; an edit changes only \
         title, body, acceptance and path hints",
        "unknown tier `mistyped` in section `Fix the parser`; an edit changes only \
         title, body, acceptance and path hints",
        "unknown min tier `mistyped` in section `Fix the parser`; an edit changes only \
         title, body, acceptance and path hints",
        "section `Fix the parser` names no task: its id= is missing or empty",
    ];
    let file = repo.join("mistyped.md");
    assert_eq!(render, not_an_edit(&run, &file, &problems));
    assert!(!dry.admitted());
    let plan_clauses = [
        "the id is derived from the title",
        "falling back to heuristics",
        "ignored, routing chooses the tier",
        "ignored, so no floor binds and the task may run at any tier",
    ];
    for clause in plan_clauses {
        assert!(!render.contains(clause), "{clause}: {render}");
    }
}
