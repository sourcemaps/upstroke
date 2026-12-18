#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

#[test]
fn the_cli_wires_the_real_containment_step_into_dispatch() {
    let source = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/main.rs"),
    )
    .expect("read this file");
    let source = source.replace("\r\n", "\n");
    let production = source
        .split("\n#[cfg(test)]\n")
        .next()
        .expect("the production region");
    assert!(
        production.len() < source.len(),
        "the split found no test module, so this census is reading the whole file"
    );

    let code: String = production
        .lines()
        .map(|line| {
            match line
                .match_indices("//")
                .find(|(at, _)| *at == 0 || !line[..*at].ends_with(':'))
            {
                Some((at, _)) => &line[..at],
                None => line,
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !code.contains("let _ = upstroke::runner::host::start_write_command"),
        "the comment strip left a doc comment's text in the code region"
    );

    assert_eq!(
        code.matches("start_write_command(").count(),
        1,
        "the CLI names the containment step more than once, so one of the calls is \
         somewhere no test drives"
    );

    for name in ["fn run() -> anyhow::Result<ExitCode> {", "fn run_wired("] {
        let start = code
            .find(name)
            .unwrap_or_else(|| panic!("`{name}` is gone from src/main.rs"));
        let body = &code[start..];
        let end = body.find("\n}\n").expect("the function ends");
        let body = &body[..end];
        assert!(
            !body.contains("Ok("),
            "`{name}` constructs a Result of its own; it is a delegation, and the only \
             reason to write one is to answer success without asking: {body}"
        );
        if name.starts_with("fn run()") {
            assert!(
                body.contains("run_wired("),
                "`run` no longer goes through the wiring the tests drive: {body}"
            );
        }
    }
}

fn fn_body_range(code: &str, signature: &str) -> Option<(usize, usize)> {
    let open = code.find(signature)? + signature.len() - 1;
    let mut depth = 0_usize;
    for (at, byte) in code.bytes().enumerate().skip(open) {
        if byte == b'{' {
            depth += 1;
        } else if byte == b'}' {
            depth -= 1;
            if depth == 0 {
                return Some((open, at));
            }
        }
    }
    None
}

fn main_error_print(source: &str) -> Option<String> {
    let code = upstroke::effects::production_code(source);
    let (main_open, main_close) = fn_body_range(&code, "fn main() -> std::process::ExitCode {")?;
    let main_whole = source
        .get(main_open..=main_close)?
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if main_whole != "{ std::process::ExitCode::from(report_exit(run()).code()) }" {
        return None;
    }
    let (open, close) = fn_body_range(
        &code,
        "fn report_exit(outcome: anyhow::Result<ExitCode>) -> ExitCode {",
    )?;
    let body = code.get(open..=close)?;
    if body.matches("!(").count() != 1 {
        return None;
    }
    let whole_body = source
        .get(open..=close)?
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let expected = "{ match outcome { Ok(code) => code, Err(error) => { let _ = writeln!(std::io::stderr(), \"{}\", error_text(&error)); ExitCode::FAILURE } } }";
    if whole_body != expected {
        return None;
    }
    let print = open + body.find("!(")?;
    let row = code.get(..print)?.matches('\n').count();
    let line = source.lines().nth(row)?;
    Some(line.trim().to_owned())
}

#[test]
fn main_prints_an_error_only_through_error_text() {
    let source = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/main.rs"),
    )
    .expect("read this file");
    let source = source.replace("\r\n", "\n");
    let expected_line = "let _ = writeln!(std::io::stderr(), \"{}\", error_text(&error));";
    assert_eq!(main_error_print(&source).as_deref(), Some(expected_line));

    let injected = source.replacen(
        "        Err(error) => {\n",
        "        Err(error) => {\n            eprint!(\"{error:#}\");\n",
        1,
    );
    assert_ne!(injected, source, "nothing was injected");
    assert!(
        main_error_print(&injected).is_none(),
        "a raw print in `report_exit` went unseen"
    );

    let injected = source.replacen(
        &format!("            {expected_line}\n"),
        &format!("            {expected_line}\n            if std::io::Write::write_all(&mut std::io::stderr(), error.to_string().as_bytes()).is_err() {{\n                return ExitCode::FAILURE;\n            }}\n"),
        1,
    );
    assert_ne!(injected, source, "nothing was injected");
    assert!(
        main_error_print(&injected).is_none(),
        "a second write to stderr in report_exit went unseen"
    );

    let injected = source.replacen(
        &format!("            {expected_line}\n"),
        &format!("            {expected_line}\n            use std::io::Write;\n            let _ = std::io::stderr().write_all(error.to_string().as_bytes());\n"),
        1,
    );
    assert_ne!(injected, source, "nothing was injected");
    assert!(
        main_error_print(&injected).is_none(),
        "a write through std::io::Write in report_exit went unseen"
    );

    let injected = source.replacen(
        "    std::process::ExitCode::from(report_exit(run()).code())\n",
        "    eprintln!(\"raw\");\n    std::process::ExitCode::from(report_exit(run()).code())\n",
        1,
    );
    assert_ne!(injected, source, "nothing was injected");
    assert!(
        main_error_print(&injected).is_none(),
        "a raw print in `main` went unseen"
    );
}

fn offer_arm(source: &str) -> Option<String> {
    let code = upstroke::effects::production_code(source);
    let start = code.find("amend::offer(")?;
    let end = start + code.get(start..)?.find("engine::resume(")?;
    code.get(start..end).map(str::to_owned)
}

fn prints_through_print_offer(source: &str) -> bool {
    offer_arm(source).is_some_and(|arm| {
        arm.matches("print_offer(&mut std::io::stdout(), &offer.render())?;")
            .count()
            == 1
            && !arm.contains("print!(")
    })
}

#[test]
fn the_resume_arm_prints_its_offer_through_print_offer() {
    let source = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("main.rs"),
    )
    .expect("read this file");
    let source = source.replace("\r\n", "\n");
    assert!(
        prints_through_print_offer(&source),
        "the resume arm prints its offer other than through print_offer"
    );

    let line = "print_offer(&mut std::io::stdout(), &offer.render())?;";
    for (replacement, what) in [
        (
            "print!(\"{}\", offer.render());",
            "the offer printed with print!",
        ),
        (
            "let _ = print_offer(&mut std::io::stdout(), &offer.render());",
            "the offer's write error dropped",
        ),
        (
            "print_offer(&mut std::io::stdout(), &offer.render())?;\n                print!(\"{}\", offer.render());",
            "a second print of the offer",
        ),
    ] {
        let injected = source.replacen(line, replacement, 1);
        assert_ne!(injected, source, "nothing was injected");
        assert!(!prints_through_print_offer(&injected), "{what} went unseen");
    }
}

fn capacity_arm(source: &str) -> Option<String> {
    let code = upstroke::effects::production_code(source);
    let head = "Command::Capacity {\n";
    for (start, _) in code.match_indices(head) {
        let rest = code.get(start + head.len()..)?;
        if rest.lines().next().map(str::trim) == Some("config,") {
            let end = start + code.get(start..)?.find("Command::Validate {")?;
            return code.get(start..end).map(str::to_owned);
        }
    }
    None
}

fn windows_block(arm: &str) -> Option<&str> {
    let after = arm.get(arm.find("if windows {")?..)?;
    after.get(..after.find("return Ok(ExitCode::SUCCESS);")?)
}

fn windows_block_close(arm: &str) -> Option<usize> {
    let flag = "if windows {";
    let open = arm.find(flag)? + flag.len() - 1;
    let mut depth = 0_usize;
    let mut close = None;
    for (at, byte) in arm.bytes().enumerate().skip(open) {
        if byte == b'{' {
            depth += 1;
        } else if byte == b'}' {
            depth -= 1;
            if depth == 0 {
                close = Some(at);
                break;
            }
        }
    }
    close
}

fn reads_windows_only_under_the_flag(source: &str) -> bool {
    let read = "tracker::read_windows(";
    let print = "print_windows(&mut std::io::stdout(), &mut std::io::stderr(), &read)?;";
    let flag = "if windows {";
    let head = "Command::Capacity {\nconfig,\npools,\nrefresh,\nwindows,\nscope,\naction: None,\n} => {\nlet repo_root = std::env::current_dir().context(                             )?;\nif windows {";
    let refresh = "tracker::refresh(";
    capacity_arm(source).is_some_and(|arm| {
        let block = windows_block(&arm).unwrap_or_default();
        let through_the_flag = arm
            .find(flag)
            .and_then(|at| arm.get(..at + flag.len()))
            .unwrap_or_default();
        let after_the_block = windows_block_close(&arm)
            .and_then(|close| arm.get(close + 1..))
            .unwrap_or_default()
            .trim_start();
        let refresh_flag = arm.len() - after_the_block.len();
        arm.matches(flag).count() == 1
            && arm.matches(read).count() == 1
            && arm.matches(print).count() == 1
            && block.contains(read)
            && block.contains(print)
            && !arm.contains("let windows")
            && !arm.contains("let _ = print_windows(")
            && through_the_flag.lines().map(str::trim).eq(head.lines())
            && after_the_block.starts_with("if refresh {")
            && arm.matches(refresh).count() == 1
            && arm.find(refresh).is_some_and(|at| at > refresh_flag)
    })
}

#[test]
fn the_capacity_arm_reads_windows_only_under_the_windows_flag() {
    let source = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("main.rs"),
    )
    .expect("read this file");
    let source = source.replace("\r\n", "\n");
    assert!(
        reads_windows_only_under_the_flag(&source),
        "the capacity arm reads the windows other than under its flag alone"
    );

    let block = "            if windows {\n";
    let print = "print_windows(&mut std::io::stdout(), &mut std::io::stderr(), &read)?;";
    let arm_start =
        "            windows,\n            scope,\n            action: None,\n        } => {\n";
    let lifted = source.replacen(
        "            if windows {\n                let read = tracker::read_windows(",
        "            let read = tracker::read_windows(",
        1,
    );
    assert_ne!(lifted, source, "the read was not lifted out of the block");
    let moved = lifted.replacen(
        "                )?;\n                print_windows(",
        "                )?;\n            if windows {\n                print_windows(",
        1,
    );
    assert_ne!(moved, lifted, "the block was not reopened after the read");
    let doubled = source.replacen(block, &format!("{block}            }}\n{block}"), 1);
    let rebinding = format!("{arm_start}            let windows = true;\n");
    let rebound = source.replacen(arm_start, &rebinding, 1);
    let ignored = source.replacen(print, &format!("let _ = {print}"), 1);
    let swap = "            let (refresh, windows) = (windows, refresh);\n";
    let swapped = source.replacen(block, &format!("{swap}{block}"), 1);
    assert_ne!(swapped, source, "the swap was not planted");
    let crossed = source.replacen(
        "            refresh,\n            windows,\n",
        "            refresh: windows,\n            windows: refresh,\n",
        1,
    );
    assert_ne!(crossed, source, "the crossed bindings were not planted");
    let refresh_block = "            if refresh {\n";
    let forced = source.replacen(
        refresh_block,
        &format!("            let refresh = true;\n{refresh_block}"),
        1,
    );
    assert_ne!(forced, source, "the forced refresh was not planted");
    for (injected, what) in [
        (moved, "the read made before the flag is tested"),
        (doubled, "a second if windows block"),
        (rebound, "the flag rebound at the arm's start"),
        (ignored, "the printing's result ignored"),
        (swapped, "the flags swapped after the repo_root line"),
        (crossed, "the pattern binding each flag to the other"),
        (forced, "refresh set between the windows block and its test"),
    ] {
        assert_ne!(injected, source, "nothing was injected for {what}");
        assert!(
            !reads_windows_only_under_the_flag(&injected),
            "{what} went unseen"
        );
    }
}

fn enclosed<'a>(code: &'a str, head: &str) -> Option<&'a str> {
    let open = *head.as_bytes().last()?;
    let close = match open {
        b'{' => b'}',
        b'(' => b')',
        _ => return None,
    };
    let start = code.find(head)? + head.len() - 1;
    let mut depth = 0_usize;
    for (at, byte) in code.bytes().enumerate().skip(start) {
        if byte == open {
            depth += 1;
        } else if byte == close {
            depth = depth.checked_sub(1)?;
            if depth == 0 {
                return code.get(start..=at);
            }
        }
    }
    None
}

fn refresh_supplies_the_process_snapshot(source: &str) -> bool {
    let snapshot = "tracker::CurlTransport::from_snapshot(std::env::vars_os().collect())";
    capacity_arm(source).is_some_and(|arm| {
        let block = enclosed(&arm, "if refresh {").unwrap_or_default();
        let passed = enclosed(block, "tracker::refresh(").unwrap_or_default();
        arm.matches("if refresh {").count() == 1
            && block.matches("from_snapshot(").count() == 1
            && passed.matches(snapshot).count() == 1
            && !block.contains("HostRunner::new()")
    })
}

#[test]
fn billing_refresh_supplies_the_process_snapshot() {
    let source = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("main.rs"),
    )
    .expect("read this file");
    let source = source.replace("\r\n", "\n");
    assert!(
        refresh_supplies_the_process_snapshot(&source),
        "the refresh block does not hand tracker::refresh the one transport built from the \
         process's environment"
    );

    let snapshot = "from_snapshot(std::env::vars_os().collect())";
    let construction = format!("tracker::CurlTransport::{snapshot}");
    let inline = format!("                    &{construction},\n");
    let argument = "                    &tracker::CurlTransport::from_snapshot(Vec::new()),\n";
    let refreshed = "                let refreshed = tracker::refresh(\n";
    let block = "            if refresh {\n";
    let host = "                let _ = upstroke::runner::host::HostRunner::new();\n";
    let emptied = source.replacen(snapshot, "from_snapshot(Vec::new())", 1);
    assert_ne!(emptied, source, "the empty input was not planted");
    let commented = emptied.replacen(
        argument,
        &format!("                    // &{construction},\n{argument}"),
        1,
    );
    assert_ne!(commented, emptied, "the comment was not planted");
    let doubled = source.replacen(
        refreshed,
        &format!("                let _ = {construction};\n{refreshed}"),
        1,
    );
    let hosted = source.replacen(refreshed, &format!("{host}{refreshed}"), 1);
    let unpassed = source.replacen(&inline, "                    &transport,\n", 1);
    assert_ne!(unpassed, source, "the argument was not replaced");
    let lifted = unpassed.replacen(
        block,
        &format!("            let transport = {construction};\n{block}"),
        1,
    );
    for (injected, what) in [
        (emptied, "the snapshot replaced with Vec::new()"),
        (commented, "the snapshot left only in a comment"),
        (doubled, "a second transport built in the refresh block"),
        (hosted, "an ordinary HostRunner::new() in the refresh block"),
        (lifted, "the transport built outside the refresh block"),
    ] {
        assert_ne!(injected, source, "nothing was injected for {what}");
        assert!(
            !refresh_supplies_the_process_snapshot(&injected),
            "{what} went unseen"
        );
    }
}
