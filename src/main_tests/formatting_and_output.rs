#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;

#[test]
fn a_one_line_error_prints_what_it_printed_before() {
    let errors = [
        anyhow::anyhow!("no run matches that id"),
        anyhow::Error::new(UpstrokeError::Io {
            path: PathBuf::from("plan-file"),
            source: std::io::Error::other("not found"),
        }),
        anyhow::Error::new(UpstrokeError::Refused {
            message: "refused plainly".to_owned(),
        })
        .context("reading the plan"),
    ];
    for error in errors {
        assert_eq!(error_text(&error), format!("error: {error:#}"));
    }
}

#[test]
fn a_control_character_in_an_error_is_printed_as_text() {
    let message = anyhow::anyhow!("message\r\t\u{7}\u{1b}\u{7f}\u{85}end");
    assert_eq!(
        error_text(&message),
        "error: message  \\u{7}\\u{1b}\\u{7f}\\u{85}end"
    );

    let context = anyhow::Error::new(UpstrokeError::Refused {
        message: "refused plainly".to_owned(),
    })
    .context("context\r\t\u{7}\u{1b}\u{7f}\u{85}end");
    assert_eq!(
        error_text(&context),
        "error: context  \\u{7}\\u{1b}\\u{7f}\\u{85}end: refused plainly"
    );

    let io = anyhow::Error::new(UpstrokeError::Io {
        path: PathBuf::from("path\r\t\u{7}\u{1b}\u{7f}\u{85}end"),
        source: std::io::Error::other("source\r\t\u{7}\u{1b}\u{7f}\u{85}end"),
    });
    assert_eq!(
        error_text(&io),
        "error: failed to read path  \\u{7}\\u{1b}\\u{7f}\\u{85}end: source  \\u{7}\\u{1b}\\u{7f}\\u{85}end: source  \\u{7}\\u{1b}\\u{7f}\\u{85}end"
    );
}

#[test]
fn every_line_of_an_error_after_its_first_is_indented() {
    let listed = vec!["first".to_owned(), "second".to_owned()];
    let listed = UpstrokeError::Validation(upstroke::error::ValidationErrors(listed));
    assert_eq!(
        error_text(&anyhow::Error::new(listed)),
        "error: plan validation failed:\n    - first\n    - second"
    );

    let forged = vec!["problem\nerror: forged".to_owned()];
    let forged = UpstrokeError::Validation(upstroke::error::ValidationErrors(forged));
    let warned = upstroke::error::WarnedError {
        error: Box::new(forged),
        warnings: vec!["warning\nwarnings:\u{1b}".to_owned()],
    };
    let warned = anyhow::Error::new(UpstrokeError::WithWarnings(warned));
    assert_eq!(
        error_text(&warned),
        "error: plan validation failed:\n    - problem\n  error: forged\n  warnings:\n    - warning\n  warnings:\\u{1b}"
    );

    let config = anyhow::Error::new(UpstrokeError::Config {
        path: PathBuf::from("bad-config"),
        message: "invalid string\nexpected `\"`, `'`".to_owned(),
    });
    assert_eq!(
        error_text(&config),
        "error: config error in bad-config: invalid string\n  expected `\"`, `'`"
    );

    let refused = anyhow::Error::new(UpstrokeError::Refused {
        message: "left\nright".to_owned(),
    });
    assert_eq!(error_text(&refused), "error: left\n  right");
}

#[test]
fn the_offer_is_printed_through_a_write_that_can_fail() {
    struct OneByte(Vec<u8>);

    impl std::io::Write for OneByte {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            match buf.first() {
                Some(byte) => {
                    self.0.push(*byte);
                    Ok(1)
                }
                None => Ok(0),
            }
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    struct Fails {
        on_flush: bool,
    }

    impl std::io::Write for Fails {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if self.on_flush {
                Ok(buf.len())
            } else {
                Err(std::io::Error::other("the offer's reader went away"))
            }
        }

        fn flush(&mut self) -> std::io::Result<()> {
            if self.on_flush {
                Err(std::io::Error::other("the offer's reader went away"))
            } else {
                Ok(())
            }
        }
    }

    let text = "resume --amend: run R\nnothing was appended or dispatched\n";
    let mut taken = Vec::new();
    print_offer(&mut taken, text).expect("a buffer takes the offer");
    assert_eq!(taken, text.as_bytes());
    let mut one_byte = OneByte(Vec::new());
    print_offer(&mut one_byte, text).expect("a writer of one byte a call takes the offer");
    assert_eq!(one_byte.0, text.as_bytes());
    for on_flush in [false, true] {
        let error =
            print_offer(&mut Fails { on_flush }, text).expect_err("a write that fails is an error");
        assert_eq!(
            error_text(&error),
            "error: printing the offer: the offer's reader went away",
            "on_flush {on_flush}"
        );
    }
}

#[test]
fn the_plan_report_is_printed_through_a_write_that_can_fail() {
    struct OneByte(Vec<u8>);

    impl std::io::Write for OneByte {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            match buf.first() {
                Some(byte) => {
                    self.0.push(*byte);
                    Ok(1)
                }
                None => Ok(0),
            }
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    struct Fails {
        on_flush: bool,
    }

    impl std::io::Write for Fails {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if self.on_flush {
                Ok(buf.len())
            } else {
                Err(std::io::Error::other("the report's reader went away"))
            }
        }

        fn flush(&mut self) -> std::io::Result<()> {
            if self.on_flush {
                Err(std::io::Error::other("the report's reader went away"))
            } else {
                Ok(())
            }
        }
    }

    let text = "Prompt: 2048 bytes, brief: 12 bytes\nNothing was asked, written, or spent.\n";
    let mut one_byte = OneByte(Vec::new());
    print_plan_report(&mut one_byte, text).expect("one byte a call takes the report");
    assert_eq!(one_byte.0, text.as_bytes());
    for on_flush in [false, true] {
        let error = print_plan_report(&mut Fails { on_flush }, text)
            .expect_err("a write that fails is an error");
        assert_eq!(
            error_text(&error),
            "error: printing the plan report: the report's reader went away",
            "on_flush {on_flush}"
        );
    }
}

#[test]
fn capacity_ask_and_close_map_outcomes_and_unreached_to_exact_exit_codes() {
    use upstroke::capacity::protocol::{
        self, Binding, CloseDeny, Closed, Deny, Grant, Name, Profile, Refusal, Time, Token, Wait,
    };

    let tok = |s: &str| Token::new(s).expect("valid token");
    let ts = |s: u64| Time::from_unix(s).expect("valid time");
    let at = ts(1_796_704_200);
    let until = ts(1_796_720_400);

    // ask: Grant -> exit 0 + single-line JSON + LF.
    let grant = Answer::Grant(Grant {
        work: tok("w-1"),
        grant: tok("g-0001"),
        agent: tok("claude-code"),
        binding: Some(Binding {
            pool: Name::of("claude-main"),
            profile: Some(Profile::new("/profiles/claude").expect("valid profile")),
        }),
        at,
        as_of: None,
    });
    let mut out = Vec::new();
    let code = finish_ask(&mut out, Ok(grant.clone())).expect("grant exits cleanly");
    assert_eq!(code, ExitCode::SUCCESS);
    assert_eq!(code.code(), 0);
    let written = String::from_utf8(out).expect("utf8");
    assert!(written.ends_with('\n'));
    let line = written.strip_suffix('\n').expect("trailing LF");
    assert!(!line.contains('\n') && !line.contains('\r'));
    assert_eq!(line, grant.render());
    assert_eq!(protocol::parse_answer(line.as_bytes()), Ok(grant));

    // ask: Wait -> exit 3 (EXIT_CAPACITY_WAIT) + single-line JSON + LF.
    let wait = Answer::Wait(Wait {
        work: tok("w-1"),
        until,
        reason: tok("pools-busy"),
        at,
        as_of: None,
    });
    let mut out = Vec::new();
    let code = finish_ask(&mut out, Ok(wait.clone())).expect("wait exits with code 3");
    assert_eq!(code, ExitCode::of(EXIT_CAPACITY_WAIT));
    assert_eq!(code.code(), 3);
    let written = String::from_utf8(out).expect("utf8");
    let line = written.strip_suffix('\n').expect("trailing LF");
    assert!(!line.contains('\n') && !line.contains('\r'));
    assert_eq!(line, wait.render());
    assert_eq!(protocol::parse_answer(line.as_bytes()), Ok(wait));

    // ask: Deny (both with work and reader-refusal work: None) -> exit 4 (EXIT_CAPACITY_DENY).
    for deny in [
        Answer::Deny(Deny {
            work: Some(tok("w-1")),
            reason: tok("work-open"),
            at,
            as_of: None,
        }),
        Answer::Deny(Deny {
            work: None,
            reason: tok("malformed"),
            at,
            as_of: None,
        }),
    ] {
        let mut out = Vec::new();
        let code = finish_ask(&mut out, Ok(deny.clone())).expect("deny exits with code 4");
        assert_eq!(code, ExitCode::of(EXIT_CAPACITY_DENY));
        assert_eq!(code.code(), 4);
        let written = String::from_utf8(out).expect("utf8");
        let line = written.strip_suffix('\n').expect("trailing LF");
        assert!(!line.contains('\n') && !line.contains('\r'));
        assert_eq!(line, deny.render());
        assert_eq!(protocol::parse_answer(line.as_bytes()), Ok(deny));
    }

    // close: Closed -> exit 0 + single-line JSON + LF.
    let closed = CloseAnswer::Closed(Closed {
        grant: tok("g-0001"),
        at,
    });
    let mut out = Vec::new();
    let code = finish_close(&mut out, Ok(closed.clone())).expect("closed exits cleanly");
    assert_eq!(code, ExitCode::SUCCESS);
    assert_eq!(code.code(), 0);
    let written = String::from_utf8(out).expect("utf8");
    let line = written.strip_suffix('\n').expect("trailing LF");
    assert!(!line.contains('\n') && !line.contains('\r'));
    assert_eq!(line, closed.render());
    assert_eq!(protocol::parse_close_answer(line.as_bytes()), Ok(closed));

    // close: ANY valid CloseAnswer::Deny(_) -> exit 4 (EXIT_CAPACITY_DENY), never Uncorrelated.
    for reason in [
        "unknown-grant",
        "closed-otherwise",
        "malformed",
        "custom:deny",
    ] {
        let deny = CloseAnswer::Deny(CloseDeny {
            reason: tok(reason),
            at,
            as_of: None,
        });
        let mut out = Vec::new();
        let code = finish_close(&mut out, Ok(deny.clone())).expect("close deny exits with code 4");
        assert_eq!(code, ExitCode::of(EXIT_CAPACITY_DENY));
        assert_eq!(code.code(), 4);
        let written = String::from_utf8(out).expect("utf8");
        let line = written.strip_suffix('\n').expect("trailing LF");
        assert!(!line.contains('\n') && !line.contains('\r'));
        assert_eq!(line, deny.render());
        assert_eq!(protocol::parse_close_answer(line.as_bytes()), Ok(deny));
    }

    // UnsupportedPlatform (Windows) -> exact refusal message, empty stdout, exit 1.
    let mut out = Vec::new();
    let ask_win = finish_ask(&mut out, Err(Unreached::UnsupportedPlatform))
        .expect_err("ask UnsupportedPlatform refuses");
    assert!(out.is_empty(), "stdout must stay empty on ask refusal");
    assert!(matches!(
        ask_win.downcast_ref::<UpstrokeError>(),
        Some(UpstrokeError::Refused { message })
            if message == "capacity ask is supported on Unix (Linux and macOS) only; Windows named-pipe support is not built yet. Nothing was requested"
    ));
    assert_eq!(report_exit(Err(ask_win)), ExitCode::FAILURE);

    let mut out = Vec::new();
    let close_win = finish_close(&mut out, Err(Unreached::UnsupportedPlatform))
        .expect_err("close UnsupportedPlatform refuses");
    assert!(out.is_empty(), "stdout must stay empty on close refusal");
    assert!(matches!(
        close_win.downcast_ref::<UpstrokeError>(),
        Some(UpstrokeError::Refused { message })
            if message == "capacity close is supported on Unix (Linux and macOS) only; Windows named-pipe support is not built yet. Nothing was closed"
    ));
    assert_eq!(report_exit(Err(close_win)), ExitCode::FAILURE);

    // Every other Unreached variant -> exit 1 (Refused) and empty stdout.
    let other_unreached = [
        Unreached::InvalidSocketPath {
            reason: "empty".to_owned(),
        },
        Unreached::NotRunning {
            socket: PathBuf::from("/tmp/serve.sock"),
        },
        Unreached::InsecureSocket {
            reason: "mode 0666".to_owned(),
        },
        Unreached::PeerAuthFailed {
            reason: "uid mismatch".to_owned(),
        },
        Unreached::RequestTooLong,
        Unreached::TimedOut,
        Unreached::NoReply,
        Unreached::TruncatedReply,
        Unreached::ProtocolRefused(Refusal::UnsupportedVersion { found: 2 }),
        Unreached::Uncorrelated {
            reason: "wrong work".to_owned(),
        },
        Unreached::Io {
            reason: "broken pipe".to_owned(),
        },
    ];
    for unreached in other_unreached {
        let mut ask_out = Vec::new();
        let ask_err = finish_ask(&mut ask_out, Err(unreached.clone()))
            .expect_err("Unreached must refuse on ask");
        assert!(
            ask_out.is_empty(),
            "stdout must stay empty on ask Unreached: {unreached:?}"
        );
        assert!(matches!(
            ask_err.downcast_ref::<UpstrokeError>(),
            Some(UpstrokeError::Refused { .. })
        ));
        assert_eq!(report_exit(Err(ask_err)), ExitCode::FAILURE);

        let mut close_out = Vec::new();
        let close_err = finish_close(&mut close_out, Err(unreached.clone()))
            .expect_err("Unreached must refuse on close");
        assert!(
            close_out.is_empty(),
            "stdout must stay empty on close Unreached: {unreached:?}"
        );
        assert!(matches!(
            close_err.downcast_ref::<UpstrokeError>(),
            Some(UpstrokeError::Refused { .. })
        ));
        assert_eq!(report_exit(Err(close_err)), ExitCode::FAILURE);
    }
}

#[test]
fn print_protocol_line_fails_closed_on_write_or_flush_error() {
    struct OneByte(Vec<u8>);

    impl std::io::Write for OneByte {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            match buf.first() {
                Some(byte) => {
                    self.0.push(*byte);
                    Ok(1)
                }
                None => Ok(0),
            }
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    enum FailMode {
        FirstWrite,
        SecondWrite,
        Flush,
    }

    struct FaultyWriter {
        mode: FailMode,
        writes: usize,
    }

    impl std::io::Write for FaultyWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.writes += 1;
            match self.mode {
                FailMode::FirstWrite if self.writes == 1 => {
                    Err(std::io::Error::other("stdout pipe broke on body"))
                }
                FailMode::SecondWrite if self.writes == 2 => {
                    Err(std::io::Error::other("stdout pipe broke on newline"))
                }
                _ => Ok(buf.len()),
            }
        }

        fn flush(&mut self) -> std::io::Result<()> {
            match self.mode {
                FailMode::Flush => Err(std::io::Error::other("stdout pipe broke on flush")),
                _ => Ok(()),
            }
        }
    }

    let line = r#"{"protocol":1,"type":"closed","grant":"g-0001","at":"2026-12-08T05:10:00Z"}"#;
    let expected = format!("{line}\n");

    let mut buf = Vec::new();
    print_protocol_line(&mut buf, line).expect("buffer takes protocol line");
    assert_eq!(buf, expected.as_bytes());

    let mut one_byte = OneByte(Vec::new());
    print_protocol_line(&mut one_byte, line).expect("one-byte writer takes protocol line");
    assert_eq!(one_byte.0, expected.as_bytes());

    for (mode, expected_msg) in [
        (
            FailMode::FirstWrite,
            "error: printing capacity protocol answer: stdout pipe broke on body",
        ),
        (
            FailMode::SecondWrite,
            "error: printing capacity protocol answer: stdout pipe broke on newline",
        ),
        (
            FailMode::Flush,
            "error: printing capacity protocol answer: stdout pipe broke on flush",
        ),
    ] {
        let mut writer = FaultyWriter { mode, writes: 0 };
        let err = print_protocol_line(&mut writer, line)
            .expect_err("write or flush error must fail closed");
        assert_eq!(error_text(&err), expected_msg);
    }

    // Also verify finish_ask and finish_close propagate stdout failure (exit 1, not 0/3/4).
    let at = upstroke::capacity::protocol::Time::from_unix(1_796_704_200).expect("time");
    let closed = CloseAnswer::Closed(upstroke::capacity::protocol::Closed {
        grant: upstroke::capacity::protocol::Token::new("g-0001").expect("tok"),
        at,
    });
    let mut failing = FaultyWriter {
        mode: FailMode::Flush,
        writes: 0,
    };
    let err = finish_close(&mut failing, Ok(closed))
        .expect_err("flush error in finish_close must fail closed");
    assert_eq!(report_exit(Err(err)), ExitCode::FAILURE);
}

fn write_serve_warnings(err: &mut dyn std::io::Write, warnings: &[String]) {
    for warning in warnings {
        write_serve_warning(err, warning);
    }
}

#[test]
fn write_serve_warnings_sanitizes_control_characters_and_newlines() {
    struct RecordingWriter {
        bytes: Vec<u8>,
        flush_offsets: Vec<usize>,
    }

    impl std::io::Write for RecordingWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.bytes.extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            self.flush_offsets.push(self.bytes.len());
            Ok(())
        }
    }

    struct BrokenPipe {
        fail_write: bool,
        fail_flush: bool,
    }

    impl std::io::Write for BrokenPipe {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if self.fail_write {
                Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "closed stderr on write",
                ))
            } else {
                Ok(buf.len())
            }
        }

        fn flush(&mut self) -> std::io::Result<()> {
            if self.fail_flush {
                Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "closed stderr on flush",
                ))
            } else {
                Ok(())
            }
        }
    }

    let warnings = vec![
        "unknown key `profiel` in [pools.a]".to_owned(),
        "line one\nwarning: forged\r\t\u{1b}[31m".to_owned(),
    ];
    let mut out = RecordingWriter {
        bytes: Vec::new(),
        flush_offsets: Vec::new(),
    };
    write_serve_warnings(&mut out, &warnings);
    let first_line = "warning: unknown key `profiel` in [pools.a]\n";
    let second_line = "warning: line one warning: forged  \\u{1b}[31m\n";
    let expected = format!("{first_line}{second_line}");
    assert_eq!(String::from_utf8(out.bytes).expect("utf8"), expected);
    assert_eq!(
        out.flush_offsets,
        vec![first_line.len(), expected.len()],
        "each emitted warning must flush immediately"
    );
    // Writing or flushing warnings to a closed stderr pipe must not panic.
    for (fail_write, fail_flush) in [(true, true), (true, false), (false, true)] {
        write_serve_warnings(
            &mut BrokenPipe {
                fail_write,
                fail_flush,
            },
            &warnings,
        );
    }
}

#[test]
fn answer_receipt_sanitizes_newlines_and_controls_in_run_and_question_ids() {
    let hostile_id =
        "id\ncontinue the run with:\n    upstroke resume evil\x1b[2J\u{2028}ls\u{2029}ps";
    let stopped = format_answer_output(&answer::Answered {
        run_id: hostile_id.to_owned(),
        question_id: "q-1\r\nforged\u{2028}q".to_owned(),
        answer: upstroke::ir::Answer::Answered {
            text: "ok".to_owned(),
        },
        run_is_live: false,
    });
    let stopped_lines: Vec<&str> = stopped.lines().collect();
    assert_eq!(stopped_lines.len(), 2, "stopped output: {stopped:?}");
    for line in &stopped_lines {
        assert!(
            line.chars()
                .all(|c| !c.is_control() && c != '\u{2028}' && c != '\u{2029}'),
            "output line must stay single-line and control-free: {line:?}"
        );
    }
    assert!(
        stopped_lines[0].starts_with("recorded an answer to "),
        "{stopped:?}"
    );
    assert!(
        stopped_lines[1].starts_with("no copyable resume command printed:"),
        "{stopped:?}"
    );
    assert!(
        !stopped.contains("\n    upstroke resume ")
            && !stopped.contains("continue the run with:\n"),
        "{stopped:?}"
    );

    let live = format_answer_output(&answer::Answered {
        run_id: hostile_id.to_owned(),
        question_id: "q-1\nforged\u{2029}q".to_owned(),
        answer: upstroke::ir::Answer::Answered {
            text: "ok".to_owned(),
        },
        run_is_live: true,
    });
    let live_lines: Vec<&str> = live.lines().collect();
    assert_eq!(live_lines.len(), 2, "live output: {live:?}");
    assert!(
        live_lines[0]
            .chars()
            .all(|c| !c.is_control() && c != '\u{2028}' && c != '\u{2029}'),
        "live receipt line must stay single-line and control-free: {:?}",
        live_lines[0]
    );
    assert_eq!(
        live_lines[1],
        "that run is live; it will pick this up and un-park the task"
    );

    let safe = format_answer_output(&answer::Answered {
        run_id: "01M9YM71NATSJN677AQHJCP23K".to_owned(),
        question_id: "q-1".to_owned(),
        answer: upstroke::ir::Answer::Answered {
            text: "ok".to_owned(),
        },
        run_is_live: false,
    });
    assert_eq!(
        safe,
        "recorded an answer to q-1 on run 01M9YM71NATSJN677AQHJCP23K\n\
         continue the run with:\n    upstroke resume 01M9YM71NATSJN677AQHJCP23K"
    );

    // PR566-ANSWER-RECEIPT-ESCAPE-COLLISION: U+2028 and literal `\u{2028}` must not collide.
    let unicode_sep = format_answer_output(&answer::Answered {
        run_id: "run-1".to_owned(),
        question_id: "q\u{2028}x".to_owned(),
        answer: upstroke::ir::Answer::Answered {
            text: "ok".to_owned(),
        },
        run_is_live: false,
    });
    let literal_escape = format_answer_output(&answer::Answered {
        run_id: "run-1".to_owned(),
        question_id: r"q\u{2028}x".to_owned(),
        answer: upstroke::ir::Answer::Answered {
            text: "ok".to_owned(),
        },
        run_is_live: false,
    });
    assert_ne!(
        unicode_sep, literal_escape,
        "distinct question ids must produce distinct receipts"
    );
    assert!(
        !unicode_sep.contains('\u{2028}') && !literal_escape.contains('\u{2028}'),
        "neither receipt may contain raw U+2028"
    );

    // PR566-ANSWER-RECEIPT-FIELD-BOUNDARY: spaces must be quoted so field boundaries stay unambiguous.
    let boundary_a = format_answer_output(&answer::Answered {
        run_id: "alpha on run beta".to_owned(),
        question_id: "q".to_owned(),
        answer: upstroke::ir::Answer::Answered {
            text: "ok".to_owned(),
        },
        run_is_live: false,
    });
    let boundary_b = format_answer_output(&answer::Answered {
        run_id: "beta".to_owned(),
        question_id: "q on run alpha".to_owned(),
        answer: upstroke::ir::Answer::Answered {
            text: "ok".to_owned(),
        },
        run_is_live: false,
    });
    assert_ne!(
        boundary_a.lines().next(),
        boundary_b.lines().next(),
        "distinct (question, run) pairs must produce distinct receipts"
    );
}
