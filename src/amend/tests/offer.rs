#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[test]
fn an_offer_holds_the_ops_a_dry_run_would_ask_about() {
    let tree = crate::workspace_manager::fixture::scratch("amend-offer");
    let repo = tree.path();
    let run = Schema4Run::started(repo, RUN);
    let file = repo.join("offer.md");
    crate::workspace_manager::fixture::write_file(
        &file,
        [RETITLED_PARSER, REACCEPTED_LEXER].concat().as_bytes(),
    );
    let prefix = &RUN[..14];

    let offered = offer(repo, prefix, &file).expect("the offer composes");

    let lines = [
        format!(
            "resume --amend: run {RUN}, {} committed line(s) of {}",
            run.committed,
            expected_path(&run.path)
        ),
        format!("offering 2 edit(s) from {}:", expected_path(&file)),
        "  parser (task 0): title, body".to_owned(),
        "  lexer (task 1): body, acceptance, path hints".to_owned(),
        "the resume checks that each task is still as this offer read it, then offers the \
         edits to the run's fold, after its recovery and before it dispatches anything; a \
         refusal ends it there"
            .to_owned(),
    ];
    let mut expected = String::new();
    for line in &lines {
        expected.push_str(line);
        expected.push('\n');
    }
    assert_eq!(offered.render(), expected);

    let basis = "the parser gains its precedence table and the lexer its error token";
    let mut opts = ResumeOptions::new(prefix.to_owned(), repo.to_path_buf());
    let applied = offered.apply_to(basis.to_owned(), &mut opts);
    assert!(matches!(applied, Ok(true)), "{applied:?}");
    assert_eq!(opts.run_id, RUN);

    let op = |key: TaskKey, text: &str| {
        let mut sections = parse_edit_file(text).sections.into_iter();
        let section = sections.next().expect("the constant is a section");
        assert!(sections.next().is_none(), "{text}");
        AmendOp::EditSpec {
            key,
            title: section.title,
            body: section.body,
            acceptance: section.acceptance,
            path_hints: section.path_hints,
        }
    };
    let ops = vec![
        op(TaskKey(0), RETITLED_PARSER),
        op(TaskKey(1), REACCEPTED_LEXER),
    ];
    let id = amendment_id(basis, &ops).expect("the expected ops encode");
    let hex = id.0.strip_prefix("a-").expect("the id begins with a-");
    assert_eq!(hex.len(), 32, "{id:?}");
    assert!(hex.bytes().all(|byte| byte.is_ascii_hexdigit()), "{id:?}");
    assert_eq!(hex, hex.to_ascii_lowercase(), "{id:?}");
    let amended = PlanAmended {
        amendment: id,
        author: AmendmentAuthor::Human {
            via: "resume --amend".to_owned(),
        },
        basis: basis.to_owned(),
        ops,
    };
    assert_eq!(opts.amendment, Some(amended));
    let started = run
        .fold
        .started()
        .expect("the started run's fold holds its run_started");
    assert_eq!(opts.composed_from.as_ref(), Some(started));
}

#[test]
fn an_offer_hands_a_resume_each_task_it_edits_as_read_in_order_of_first_mention() {
    let tree = crate::workspace_manager::fixture::scratch("amend-offer-read");
    let repo = tree.path();
    let _run = Schema4Run::started(repo, RUN);
    let file = repo.join("offer.md");
    crate::workspace_manager::fixture::write_file(
        &file,
        [REACCEPTED_LEXER, RETITLED_PARSER].concat().as_bytes(),
    );

    let offered = offer(repo, RUN, &file).expect("the offer composes");
    let mut opts = ResumeOptions::new(RUN.to_owned(), repo.to_path_buf());
    let applied = offered.apply_to("the lexer, then the parser".to_owned(), &mut opts);
    assert!(matches!(applied, Ok(true)), "{applied:?}");

    let observed = observe(repo, RUN)
        .expect("the run is observed")
        .expect("the run is a schema-4 run");
    let registry = observed.registry().expect("the run records its registry");
    let entry = |id: &str| {
        registry
            .key_of(id)
            .and_then(|key| registry.get(key))
            .cloned()
            .expect("the fixture's plan names the task")
    };
    assert_eq!(
        opts.composed_over,
        Some(vec![entry("lexer"), entry("parser")])
    );
}

#[test]
fn the_debug_of_applied_options_names_the_tasks_read_and_not_their_replaced_text() {
    let tree = crate::workspace_manager::fixture::scratch("amend-options-debug");
    let repo = tree.path();
    let _run = Schema4Run::started(repo, RUN);
    let file = repo.join("offer.md");
    crate::workspace_manager::fixture::write_file(
        &file,
        b"## Build the lexer\n<!-- upstroke: id=lexer -->\nReplacement.\n",
    );

    let offered = offer(repo, RUN, &file).expect("the offer composes");
    let mut opts = ResumeOptions::new(RUN.to_owned(), repo.to_path_buf());
    let applied = offered.apply_to(String::new(), &mut opts);
    assert!(matches!(applied, Ok(true)), "{applied:?}");

    let debug = format!("{opts:?}");
    assert!(debug.contains("Replacement."), "{debug}");
    assert!(
        !debug.contains("Turn the source text into tokens."),
        "{debug}"
    );
    assert!(debug.contains("composed_over: Some([TaskKey("), "{debug}");
}

#[test]
fn an_offer_reads_a_task_once_however_many_sections_name_it() {
    let tree = crate::workspace_manager::fixture::scratch("amend-offer-read-once");
    let repo = tree.path();
    let _run = Schema4Run::started(repo, RUN);
    let file = repo.join("offer.md");
    crate::workspace_manager::fixture::write_file(
        &file,
        [REWORDED_DOCS, REPHRASED_DOCS].concat().as_bytes(),
    );

    let offered = offer(repo, RUN, &file).expect("the offer composes");
    let mut opts = ResumeOptions::new(RUN.to_owned(), repo.to_path_buf());
    let applied = offered.apply_to("the docs, worded twice".to_owned(), &mut opts);
    assert!(matches!(applied, Ok(true)), "{applied:?}");

    let observed = observe(repo, RUN)
        .expect("the run is observed")
        .expect("the run is a schema-4 run");
    let registry = observed.registry().expect("the run records its registry");
    let docs = registry
        .key_of("docs")
        .and_then(|key| registry.get(key))
        .cloned()
        .expect("the fixture's plan names the docs task");
    let Some(amended) = &opts.amendment else {
        panic!("the offer of two sections sets no amendment");
    };
    let keys: Vec<TaskKey> = amended
        .ops
        .iter()
        .map(|AmendOp::EditSpec { key, .. }| *key)
        .collect();
    assert_eq!(keys, [docs.key, docs.key], "{amended:?}");
    assert_eq!(opts.composed_over, Some(vec![docs]));
}

#[test]
fn an_offer_with_file_problems_lists_them_and_holds_no_request() {
    let tree = crate::workspace_manager::fixture::scratch("amend-offer-problems");
    let repo = tree.path();
    let parsed = crate::plan::markdown::MarkdownPlanAdapter
        .parse_with_warnings(&[PARSER, LEXER, CHECKS].concat())
        .expect("a plan with a task of two dependencies parses");
    assert_eq!(parsed.warnings, Vec::<String>::new());
    let run = Schema4Run::started_with(repo, RUN, parsed.plan);
    let file = repo.join("two.md");
    let lexer_tier = lexer_writing("tier=mid");
    crate::workspace_manager::fixture::write_file(
        &file,
        [PRINTER, lexer_tier.as_str()].concat().as_bytes(),
    );

    let offered = offer(repo, RUN, &file).expect("the offer answers");

    let tier = differs("tier", "mid", "frontier");
    let expected = format!(
        "resume --amend: run {RUN}, {} committed line(s) of {}\n\
         not an edit this run can be asked about: 2 problem(s) in {}\n  \
         section `Print the tokens`: id=printer is not a task of this run\n  \
         {tier}\n\
         nothing was appended or dispatched\n",
        run.committed,
        expected_path(&run.path),
        expected_path(&file)
    );
    assert_eq!(offered.render(), expected);

    let basis = "the lexer is asked for a cheaper tier";
    let mut opts = ResumeOptions::new(RUN.to_owned(), repo.to_path_buf());
    let applied = offered.apply_to(basis.to_owned(), &mut opts);
    assert!(matches!(applied, Ok(false)), "{applied:?}");
    assert_eq!(opts.run_id, RUN);
    assert_eq!(opts.amendment, None);
    assert_eq!(opts.composed_from, None);
}

#[test]
fn an_offer_reads_a_stopped_run_and_changes_nothing_on_disk() {
    let tree = crate::workspace_manager::fixture::scratch("amend-offer-stopped");
    let repo = tree.path();
    let run = Schema4Run::started(repo, RUN);
    let parked = Schema4Run::parked(repo, PARKED);
    let file = repo.join("offer.md");
    crate::workspace_manager::fixture::write_file(&file, RETITLED_PARSER.as_bytes());
    let before = snapshot(repo);
    for log in [&run.path, &parked.path] {
        assert!(
            matches!(before.get(log), Some(Some(bytes)) if !bytes.is_empty()),
            "the snapshot holds no bytes of {}",
            log.display()
        );
    }

    let offered = offer(repo, PARKED, &file).expect("the parked run offers");
    let render = offered.render();
    let first = format!(
        "resume --amend: run {PARKED}, {} committed line(s) of {}",
        parked.committed,
        expected_path(&parked.path)
    );
    assert_eq!(render.lines().next(), Some(first.as_str()), "{render}");
    assert!(render.contains("offering 1 edit(s)"), "{render}");

    let basis = "the parser gains its precedence table";
    let mut opts = ResumeOptions::new(PARKED.to_owned(), repo.to_path_buf());
    let applied = offered.apply_to(basis.to_owned(), &mut opts);
    assert!(matches!(applied, Ok(true)), "{applied:?}");
    assert_eq!(opts.run_id, PARKED);
    let Some(amended) = &opts.amendment else {
        panic!("an offer on a parked run sets no amendment");
    };
    let Some(started) = &opts.composed_from else {
        panic!("an offer on a parked run hands no run_started");
    };
    assert_eq!(started.run_id, PARKED);
    let [AmendOp::EditSpec { key, title, .. }] = amended.ops.as_slice() else {
        panic!("the amendment holds other than one edit: {amended:?}");
    };
    assert_eq!(*key, TaskKey(0), "{amended:?}");
    assert_eq!(title.as_str(), "Shape the parser grammar");

    let after = snapshot(repo);
    let changed: Vec<&PathBuf> = before
        .keys()
        .chain(after.keys())
        .filter(|path| before.get(*path) != after.get(*path))
        .collect();
    assert!(after == before, "an offer changed {changed:?}");
}

#[test]
fn the_same_basis_and_edits_give_one_amendment_id_and_another_basis_another() {
    let _tree = crate::workspace_manager::fixture::scratch("amend-offer-id");
    let edit = |body: &str| {
        vec![AmendOp::EditSpec {
            key: TaskKey(0),
            title: "Shape the parser grammar".to_owned(),
            body: body.to_owned(),
            acceptance: vec!["the grammar names every token".to_owned()],
            path_hints: vec!["src/parser".to_owned()],
        }]
    };
    let first = edit("Write the grammar, with its precedence table.");
    let second = edit("Write the grammar, with its associativity table.");
    let basis = "the parser gains its precedence table";
    let other = "the parser gains its associativity table";

    let once = amendment_id(basis, &first).expect("the ops encode");
    let again = amendment_id(basis, &first).expect("the ops encode");
    assert_eq!(once, again);
    let rebased = amendment_id(other, &first).expect("the ops encode");
    assert_ne!(once, rebased);
    let reworded = amendment_id(basis, &second).expect("the ops encode");
    assert_ne!(once, reworded);

    for id in [&once, &rebased, &reworded] {
        let hex = id.0.strip_prefix("a-").expect("the id begins with a-");
        assert_eq!(hex.len(), 32, "{id:?}");
        assert!(hex.bytes().all(|byte| byte.is_ascii_hexdigit()), "{id:?}");
        assert_eq!(hex, hex.to_ascii_lowercase(), "{id:?}");
    }
}
