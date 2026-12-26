#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[test]
fn a_dry_run_admits_an_edit_and_names_what_it_changes() {
    let tree = crate::workspace_manager::fixture::scratch("amend-admits");
    let repo = tree.path();
    let run = Schema4Run::started(repo, RUN);

    let dry = dry_run_of(repo, "admit.md", &[RETITLED_PARSER, REACCEPTED_LEXER]);

    let lines = [
        "would admit: 2 edit(s)",
        "  parser (task 0): title, body",
        "  lexer (task 1): body, acceptance, path hints",
    ];
    assert_eq!(dry.render(), expected(&run, &lines));
    assert!(dry.admitted());
}

#[test]
fn a_dry_run_prints_the_folds_own_refusal() {
    let tree = crate::workspace_manager::fixture::scratch("amend-refuses");
    let repo = tree.path();
    let run = Schema4Run::started(repo, RUN);

    let restated = dry_run_of(repo, "restated.md", &[LEXER]);
    let refusal = refused(AmendmentRefusal::Unchanged { key: 1 });
    let lines = [refusal.as_str(), "  lexer (task 1)"];
    assert_eq!(restated.render(), expected(&run, &lines));
    assert!(!restated.admitted());

    let twice = dry_run_of(repo, "twice.md", &[REWORDED_DOCS, REPHRASED_DOCS]);
    let refusal = refused(AmendmentRefusal::KeyTwice { key: 2 });
    let lines = [refusal.as_str(), "  docs (task 2)", "  docs (task 2)"];
    assert_eq!(twice.render(), expected(&run, &lines));
    assert!(!twice.admitted());
}

#[test]
fn a_second_section_that_changes_nothing_refuses_the_whole_edit() {
    let tree = crate::workspace_manager::fixture::scratch("amend-second-unchanged");
    let repo = tree.path();
    let run = Schema4Run::started(repo, RUN);

    let second = dry_run_of(repo, "second.md", &[RETITLED_PARSER, LEXER]);
    let refusal = refused(AmendmentRefusal::Unchanged { key: 1 });
    let lines = [refusal.as_str(), "  parser (task 0)", "  lexer (task 1)"];
    assert_eq!(second.render(), expected(&run, &lines));
    assert!(!second.admitted());
}

#[test]
fn an_absent_file_and_an_unknown_run_are_errors_not_verdicts() {
    let tree = crate::workspace_manager::fixture::scratch("amend-errors");
    let repo = tree.path();
    let _run = Schema4Run::started(repo, RUN);

    let absent = repo.join("absent.md");
    let Err(error) = dry_run(repo, RUN, &absent) else {
        panic!("an absent edit file is an error, not a verdict");
    };
    assert!(
        matches!(&error, UpstrokeError::Io { path, .. } if *path == absent),
        "{error}"
    );

    let garbled = repo.join("garbled.md");
    crate::workspace_manager::fixture::write_file(&garbled, b"## Lexer\n\xff\n");
    let Err(error) = dry_run(repo, RUN, &garbled) else {
        panic!("an edit file that is not UTF-8 is an error, not a verdict");
    };
    assert!(
        matches!(&error, UpstrokeError::Refused { message } if message.contains("UTF-8")),
        "{error}"
    );

    let good = dry_run_of(repo, "good.md", &[RETITLED_PARSER]);
    assert!(good.admitted());
    let file = repo.join("good.md");
    let unknown = dry_run(repo, "01AMENDNOSUCHRUN0000000001", &file);
    assert!(unknown.is_err(), "a run id that no run has is an error");
}

#[test]
fn a_stopped_run_is_not_checked_and_a_halted_run_is_refused_by_the_fold() {
    let tree = crate::workspace_manager::fixture::scratch("amend-stopped");
    let repo = tree.path();
    let _run = Schema4Run::started(repo, RUN);
    let parked = Schema4Run::parked(repo, PARKED);
    let halted = Schema4Run::halted(repo, HALTED);
    let started = dry_run_of(repo, "edit.md", &[RETITLED_PARSER, REACCEPTED_LEXER]);
    assert!(started.admitted(), "{}", started.render());
    let file = repo.join("edit.md");

    let stopped = dry_run(repo, PARKED, &file).expect("the parked run answers");
    let render = stopped.render();
    let line = not_checked(PARKED, "parked on unanswered questions");
    assert_eq!(render, expected_for(PARKED, &parked, &[line.as_str()]));
    dry_run_of(
        repo,
        "it's a review.md",
        &[RETITLED_PARSER, REACCEPTED_LEXER],
    );
    let quoted = repo.join("it's a review.md");
    let stopped_quoted = dry_run(repo, PARKED, &quoted).expect("the parked run answers");
    assert_eq!(
        stopped_quoted.render(),
        expected_for(PARKED, &parked, &[line.as_str()]),
        "the hint names no file"
    );
    assert!(!render.contains("terminal"), "{render}");
    assert!(!stopped.admitted());

    let over = FoldError::RunIsOver {
        kind: "plan_amended",
        outcome: "halted",
    }
    .to_string();
    assert!(over.contains("terminal"), "{over}");
    let refusal = format!("would refuse: {over}");
    let ended = dry_run(repo, HALTED, &file).expect("the halted run answers");
    let render = ended.render();
    assert!(render.contains(&refusal), "{render}");
    let lines = [refusal.as_str(), "  parser (task 0)", "  lexer (task 1)"];
    assert_eq!(render, expected_for(HALTED, &halted, &lines));
    assert!(!ended.admitted());

    for (outcome, reason) in [
        (RunOutcome::Complete, None),
        (RunOutcome::Parked, Some("parked on unanswered questions")),
        (RunOutcome::Halted, None),
        (RunOutcome::BudgetExceeded, Some("at its budget")),
    ] {
        assert_eq!(stopped_reason(&outcome), reason, "{outcome:?}");
    }
}

#[test]
fn a_budget_stopped_run_names_the_resume_command_the_run_end_report_names() {
    let tree = crate::workspace_manager::fixture::scratch("amend-budget");
    let repo = tree.path();
    let _run = Schema4Run::started(repo, RUN);
    let budget = Schema4Run::budget_stopped(repo, BUDGET, BudgetKind::Run);
    dry_run_of(repo, "edit.md", &[RETITLED_PARSER]);
    let file = repo.join("edit.md");

    let stopped = dry_run(repo, BUDGET, &file).expect("the budget-stopped run answers");
    let render = stopped.render();
    let line = "not checked: run 01AMENDBUDGET0000000000001 is stopped (at its budget) and \
                takes no record until it is resumed. The resume that takes an edit file asks \
                the fold itself, after its recovery and before it dispatches anything: \
                upstroke resume 01AMENDBUDGET0000000000001 --budget <usd> --amend <file>"
        .to_owned();
    let note = crate::engine::RunReport::budget_stop_resume_note(Some(BudgetKind::Run))
        .expect("a stop at the run ceiling is given the config reminder note");
    assert_eq!(
        render,
        expected_for(BUDGET, &budget, &[line.as_str(), note])
    );
    let command = crate::engine::RunReport::budget_resume_command(BUDGET)
        .expect("canonical run id gets a resume command");
    assert!(render.contains(&command), "{command}: {render}");
    assert!(!stopped.admitted());
}

#[test]
fn a_task_ceiling_stopped_run_is_given_the_resume_command_without_the_run_ceiling_flag() {
    let tree = crate::workspace_manager::fixture::scratch("amend-task-budget");
    let repo = tree.path();
    let _run = Schema4Run::started(repo, RUN);
    let budget = Schema4Run::budget_stopped(repo, TASK_BUDGET, BudgetKind::Task);
    dry_run_of(repo, "edit.md", &[RETITLED_PARSER]);
    let file = repo.join("edit.md");

    let stopped = dry_run(repo, TASK_BUDGET, &file).expect("the budget-stopped run answers");
    let render = stopped.render();
    let line = "not checked: run 01AMENDTASKBUDGET000000001 is stopped (at its budget) and \
                takes no record until it is resumed. The resume that takes an edit file asks \
                the fold itself, after its recovery and before it dispatches anything: \
                upstroke resume 01AMENDTASKBUDGET000000001 --amend <file>"
        .to_owned();
    let note = crate::engine::RunReport::budget_stop_resume_note(Some(BudgetKind::Task))
        .expect("a stop at a task ceiling is given the note");
    assert_eq!(
        note,
        "note: a run ceiling given on an earlier command line \
         and a config given to an earlier resume are not kept by this resume; \
         to keep them, give them again on this command"
    );
    assert_eq!(
        render,
        expected_for(TASK_BUDGET, &budget, &[line.as_str(), note])
    );
    let command =
        crate::engine::RunReport::budget_stop_resume_command(TASK_BUDGET, Some(BudgetKind::Task))
            .expect("canonical run id gets a resume command");
    assert!(render.contains(&command), "{command}: {render}");
    let mut lines = render.lines();
    let not_checked_line = lines
        .find(|text| text.starts_with("not checked:"))
        .expect("a line starts with `not checked:`");
    let note_line = lines.next().expect("a line follows `not checked:`");
    assert_eq!(note_line, note, "the note follows `not checked:`");
    for advice in [not_checked_line, note_line] {
        assert!(!advice.contains("--budget"), "{advice}");
    }
    assert!(!stopped.admitted());
}

#[test]
fn a_dry_run_changes_nothing_on_disk() {
    let tree = crate::workspace_manager::fixture::scratch("amend-disk");
    let repo = tree.path();
    let run = Schema4Run::started(repo, RUN);
    let parked = Schema4Run::parked(repo, PARKED);
    let admit = repo.join("admit.md");
    let restated = repo.join("restated.md");
    let unknown = repo.join("unknown.md");
    let write = crate::workspace_manager::fixture::write_file;
    write(
        &admit,
        [RETITLED_PARSER, REACCEPTED_LEXER].concat().as_bytes(),
    );
    write(&restated, LEXER.as_bytes());
    write(&unknown, PRINTER.as_bytes());
    let before = snapshot(repo);
    for log in [&run.path, &parked.path] {
        assert!(
            matches!(before.get(log), Some(Some(bytes)) if !bytes.is_empty()),
            "the snapshot holds no bytes of {}",
            log.display()
        );
    }

    let admits = dry_run(repo, RUN, &admit).expect("answer A");
    let lines = [
        "would admit: 2 edit(s)",
        "  parser (task 0): title, body",
        "  lexer (task 1): body, acceptance, path hints",
    ];
    assert_eq!(admits.render(), expected(&run, &lines));
    assert!(admits.admitted());

    let refuses = dry_run(repo, RUN, &restated).expect("answer B");
    let refusal = refused(AmendmentRefusal::Unchanged { key: 1 });
    let lines = [refusal.as_str(), "  lexer (task 1)"];
    assert_eq!(refuses.render(), expected(&run, &lines));
    assert!(!refuses.admitted());

    let problem = "section `Print the tokens`: id=printer is not a task of this run";
    let reports = dry_run(repo, RUN, &unknown).expect("answer C");
    assert_eq!(reports.render(), not_an_edit(&run, &unknown, &[problem]));
    assert!(!reports.admitted());

    let stops = dry_run(repo, PARKED, &admit).expect("answer D");
    let line = not_checked(PARKED, "parked on unanswered questions");
    assert_eq!(
        stops.render(),
        expected_for(PARKED, &parked, &[line.as_str()])
    );
    assert!(!stops.admitted());

    let after = snapshot(repo);
    let changed: Vec<&PathBuf> = before
        .keys()
        .chain(after.keys())
        .filter(|path| before.get(*path) != after.get(*path))
        .collect();
    assert!(after == before, "a dry run changed {changed:?}");
}

#[cfg(unix)]
#[test]
fn an_edit_file_piped_through_a_fifo_is_read_to_its_end() {
    use std::sync::mpsc::RecvTimeoutError;
    use std::time::Duration;

    // `REACCEPTED_LEXER` with its marker comment moved to the end, and no line feed after
    // it. The marker alone names the task and its last byte closes it, so the edit cut
    // short at any byte leaves no section that names the lexer.
    const LEXER_MARKED_LAST: &str = "## Build the lexer\n\
        Turn the source text into tokens.\n\
        \n\
        Acceptance:\n\
        - every token carries its span\n\
        - an unknown byte becomes an error token\n\
        <!-- upstroke: id=lexer paths=src/lexer,src/span -->";

    let tree = crate::workspace_manager::fixture::scratch("amend-fifo");
    let repo = tree.path();
    let run = Schema4Run::started(repo, RUN);
    // 2 MiB of line feeds, twice Linux's `pipe-max-size` (1 MiB by default), the largest pipe
    // buffer an unprivileged reader can set: no single read of the fifo can hold the whole
    // edit, so a reader that stops after one read never reaches the lexer's marker.
    let padding = "\n".repeat(2 * 1024 * 1024);
    let bytes = [RETITLED_PARSER, padding.as_str(), LEXER_MARKED_LAST]
        .concat()
        .into_bytes();
    let padded = RETITLED_PARSER.len() + padding.len();
    let lines = [
        "would admit: 2 edit(s)",
        "  parser (task 0): title, body",
        "  lexer (task 1): body, acceptance, path hints",
    ];
    let whole = expected(&run, &lines);
    let control = repo.join("control.md");
    let fifo = repo.join("piped.md");
    crate::workspace_manager::fixture::make_fifo(&fifo);

    // One deadline bounds everything from here on: the three controls, the fifo's dry run
    // and its writer. It catches a wedged end, and a healthy run ends long before it.
    let bound = Duration::from_secs(60);
    let deadline = crate::util::test_ambient::instant_now() + bound;
    let piped = fifo.clone();
    let piped_bytes = bytes.clone();
    let (wrote, writes) = std::sync::mpsc::channel();
    let writing = std::thread::spawn(move || {
        crate::workspace_manager::fixture::write_file(&piped, &piped_bytes);
        // Sent before the thread ends, and so before its thread-local destructors run.
        let _ = wrote.send(());
    });
    let (answered, answers) = std::sync::mpsc::channel();
    let repo = repo.to_path_buf();
    let reading = std::thread::spawn(move || {
        // The controls come first, through an ordinary file at one path, while the writer
        // waits for the fifo to be opened: the whole bytes give the answer the fifo must give,
        // and the bytes cut short give another.
        let render_of = |content: &[u8]| {
            crate::workspace_manager::fixture::write_file(&control, content);
            dry_run(&repo, RUN, &control)
                .expect("the dry run answers an ordinary file")
                .render()
        };
        let controls = [
            render_of(&bytes),
            render_of(&bytes[..bytes.len() - 1]),
            render_of(&bytes[..padded]),
        ];
        let answer = dry_run(&repo, RUN, &fifo)
            .map(|dry| (dry.render(), dry.admitted()))
            .map_err(|error| error.to_string());
        // A send fails only after the test has failed and stopped waiting.
        let _ = answered.send((controls, answer));
    });

    // Both waits take turns in short slices under the one deadline, so a thread that ends
    // without its message fails the test at once, with no wait for the other.
    let slice = Duration::from_millis(10);
    let mut reply = None;
    let mut written = false;
    loop {
        if !written {
            match writes.recv_timeout(slice) {
                Ok(()) => written = true,
                Err(RecvTimeoutError::Disconnected) => panic!(
                    "the writer failed: its thread ended without its message, so \
                     `write_file` did not write the whole edit file into the fifo"
                ),
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
        if reply.is_none() {
            match answers.recv_timeout(slice) {
                Ok(received) => reply = Some(received),
                Err(RecvTimeoutError::Disconnected) => {
                    panic!("the dry run's thread ended without an answer")
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
        let missing = match (reply.is_some(), written) {
            (true, true) => break,
            (true, false) => "the writer did not finish writing the edit file into the fifo",
            (false, true) => "the dry run did not answer",
            (false, false) => "the dry run did not answer, and the writer did not finish",
        };
        assert!(
            crate::util::test_ambient::instant_now() < deadline,
            "{missing} within {bound:?}"
        );
    }
    #[deny(clippy::unreachable)]
    let Some(([full, short, parser_only], answer)) = reply else {
        panic!("the wait ends only once the dry run has answered")
    };
    assert!(written, "the FIFO writer must finish before the wait ends");
    assert_eq!(full, whole, "the whole bytes");
    assert_ne!(short, whole, "the bytes without their last byte");
    assert_ne!(parser_only, whole, "the bytes cut where the padding ends");
    let (render, admitted) = answer.expect("the dry run answers");
    assert_eq!(render, whole, "the fifo's render");
    assert!(admitted);
    // Neither thread is joined: a join also waits for a thread's thread-local destructors,
    // and no deadline bounds that wait. Dropping a handle detaches its thread.
    drop(writing);
    drop(reading);
}

#[test]
fn dry_run_and_schema_4_status_omit_copyable_resume_command_for_non_shell_safe_run_ids() {
    #[cfg(unix)]
    const BAD_IDS: &[&str] = &[
        "review copy",
        "01ABCZT'JR'",
        "trial*",
        "x\u{2028}FORGED\u{2029}y",
    ];
    #[cfg(not(unix))]
    const BAD_IDS: &[&str] = &["review copy", "01ABCZT'JR'", "x\u{2028}FORGED\u{2029}y"];
    for &bad_id in BAD_IDS {
        let tree = crate::workspace_manager::fixture::scratch("amend-non-canonical");
        let repo = tree.path();
        let _interrupted = Schema4Run::started(repo, bad_id);
        let status = crate::status::load(repo, Some(bad_id)).expect("schema-4 status");
        let status_rendered = crate::status::render(&status);
        assert!(
            !status_rendered.contains('\u{2028}') && !status_rendered.contains('\u{2029}'),
            "schema-4 status must escape Unicode line/paragraph separators for {bad_id:?}:\n{status_rendered}"
        );
        assert!(
            !status_rendered.contains(&format!("upstroke resume {bad_id}")),
            "schema-4 status must not print unquoted resume for {bad_id:?}:\n{status_rendered}"
        );
        assert!(
            status_rendered.contains(&format!(
                "no copyable resume command printed: run id {bad_id:?} is not shell-safe"
            )) && status_rendered.contains("schema-4 resume refuses non-ULID run ids")
                && !status_rendered.contains("quote it for your shell"),
            "schema-4 status should explain ULID refusal for {bad_id:?}:\n{status_rendered}"
        );

        for budget_kind in [BudgetKind::Run, BudgetKind::Task] {
            let stopped_tree =
                crate::workspace_manager::fixture::scratch("amend-non-canonical-budget");
            let stopped_repo = stopped_tree.path();
            let _budget = Schema4Run::budget_stopped(stopped_repo, bad_id, budget_kind);
            let file = stopped_repo.join("edit.md");
            crate::workspace_manager::fixture::write_file(&file, RETITLED_PARSER.as_bytes());
            let stopped = dry_run(stopped_repo, bad_id, &file).expect("amend dry_run");
            let amend_rendered = stopped.render();
            assert!(
                !amend_rendered.contains('\u{2028}') && !amend_rendered.contains('\u{2029}'),
                "amend --dry-run must escape Unicode line/paragraph separators for {bad_id:?}:\n{amend_rendered}"
            );
            let refusal = crate::workspace_manager::WorkspaceManager::derive(
                stopped_repo,
                stopped_repo,
                bad_id,
                "review",
            )
            .expect_err("schema-4 workspace rejects this run id");
            assert!(refusal.to_string().contains("ULID"), "{refusal}");
            assert!(
                !amend_rendered.contains(&format!("upstroke resume {bad_id}")),
                "amend --dry-run must not print unquoted resume for {bad_id:?}:\n{amend_rendered}"
            );
            assert!(
                !amend_rendered.contains("on this command"),
                "amend --dry-run must not emit a command note when the command is suppressed for {bad_id:?}:\n{amend_rendered}"
            );
            assert!(
                amend_rendered.contains(&format!(
                    "no copyable resume command printed: run id {bad_id:?} is not shell-safe"
                )) && amend_rendered.contains("schema-4 resume refuses non-ULID run ids")
                    && !amend_rendered.contains("quote it for your shell"),
                "amend --dry-run should explain ULID refusal for {bad_id:?}:\n{amend_rendered}"
            );
        }
    }
}
