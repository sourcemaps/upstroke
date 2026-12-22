#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::ci_model::{
    BUILD_ARCHIVE_WINDOWS, CI_WORKFLOW, GOLDEN_IMAGE_TOOLCHAIN, RUSTFLAGS_KEY,
    WINDOWS_SHARD_WITNESS,
};
use super::workflow::{ci_workflow_text, complaint_codes, parse_workflow, rustflags_complaints};

const PACKAGE: &str = "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";

pub(super) fn host_unit_cases() -> [(&'static str, String, bool, Option<&'static str>); 10] {
    [
        ("host-unit-plain", PACKAGE.to_owned(), false, None),
        (
            "host-unit-build-file",
            PACKAGE.to_owned(),
            true,
            Some("build.rs"),
        ),
        (
            "host-unit-named-build",
            format!("{PACKAGE}build = \"gen.rs\"\n"),
            false,
            Some("[package] build = \"gen.rs\""),
        ),
        (
            "host-unit-build-disabled",
            format!("{PACKAGE}build = false\n"),
            true,
            None,
        ),
        (
            "host-unit-proc-macro",
            format!("{PACKAGE}\n[lib]\nproc-macro = true\n"),
            false,
            Some("proc-macro"),
        ),
        (
            "host-unit-proc-macro-underscore",
            format!("{PACKAGE}\n[lib]\nproc_macro = true\n"),
            false,
            Some("proc_macro"),
        ),
        (
            "host-unit-crate-type-proc-macro",
            format!("{PACKAGE}\n[lib]\ncrate-type = [\"proc-macro\"]\n"),
            false,
            Some("crate-type"),
        ),
        (
            "host-unit-crate-type-underscore-proc-macro",
            format!("{PACKAGE}\n[lib]\ncrate_type = [\"proc-macro\"]\n"),
            false,
            Some("crate_type"),
        ),
        (
            "host-unit-crate-type-library",
            format!("{PACKAGE}\n[lib]\ncrate-type = [\"cdylib\", \"rlib\"]\n"),
            false,
            None,
        ),
        (
            "host-unit-workspace",
            format!("{PACKAGE}\n[workspace]\n"),
            false,
            Some("workspace"),
        ),
    ]
}

pub(super) fn assert_host_unit_complaints(tag: &str, complaints: &[String], cause: Option<&str>) {
    match cause {
        None => assert!(
            complaints.is_empty(),
            "{tag}: the package declares no host unit, yet: {complaints:?}"
        ),
        Some(cause) => {
            assert_eq!(
                complaints.len(),
                1,
                "{tag}: one host unit, so one complaint naming `{cause}`: {complaints:?}"
            );
            assert!(
                complaints.iter().all(|complaint| complaint.contains(cause)),
                "{tag}: the complaint does not name `{cause}`: {complaints:?}"
            );
        }
    }
}

fn windows_suite_wait_complaints(script: &str) -> Vec<&'static str> {
    let follows = |earlier: &str, later: &str| {
        script
            .find(earlier)
            .zip(script.find(later))
            .is_some_and(|(earlier, later)| earlier < later)
    };
    let lists = "$left = @(Get-CimInstance Win32_Process -Filter \"Name LIKE 'upstroke%'\"); ";
    let exits = "if ($code -ne 0) { exit $code }\n";
    let throws = "if ($left.Count -gt 0) { throw ";
    let counts = "$passed = ";
    let questions = "$path_rustc = ((rustc --version) | Out-String).Trim(); $cargo = ((cargo --version) | Out-String).Trim()";
    let version = GOLDEN_IMAGE_TOOLCHAIN.replace('.', "\\.");
    let refusal = format!(
        "if ($path_rustc -notmatch '^rustc {version} ' -or $cargo -notmatch '^cargo {version} ') \
         {{ throw \"the shard would run on '$path_rustc' (PATH's rustc) and '$cargo', not the \
         image's {GOLDEN_IMAGE_TOOLCHAIN}: a compiler was chosen by something other than this \
         workflow\" }}"
    );
    let paths = "$out = Join-Path $env:RUNNER_TEMP 'suite-stdout.log'; $err = Join-Path $env:RUNNER_TEMP 'suite-stderr.log'; $nextest = Join-Path $env:RUNNER_TEMP 'nextest-bin\\cargo-nextest.exe'; $archive = Join-Path $env:RUNNER_TEMP 'upstroke-tests-windows.tar.zst'";
    let catches = "catch { if ($code -ne 0) { \"reading the suite's output or listing the processes it left failed: $_\" } else { throw } }";
    let run_prefix = "$suite = Start-Process -FilePath $nextest -ArgumentList \"nextest run --profile ci --color never --archive-file `\"$archive`\" --workspace-remap `\"$env:GITHUB_WORKSPACE`\" --partition count:${{ matrix.partition }}\" ";
    let lines: Vec<&str> = script.lines().collect();
    let run_at = lines.iter().position(|line| line.starts_with(run_prefix));
    let mut out = Vec::new();

    let waited = |line: &str| {
        line.to_ascii_lowercase()
            .match_indices("start-process")
            .all(|(at, _)| {
                let started = line[..at]
                    .strip_suffix(" = ")
                    .and_then(|before| before.rsplit([' ', '{', ';', '(']).next())
                    .filter(|name| name.len() > 1 && name.starts_with('$'));
                let statement_ends = line[at..].find(';').map(|end| &line[at + end..]);
                started.zip(statement_ends).is_some_and(|(name, rest)| {
                    rest.starts_with(&format!("; $null = {name}.Handle; {name}.WaitForExit();"))
                })
            })
    };
    let waits_for_descendants = script
        .to_lowercase()
        .split(['-', '\u{2013}', '\u{2014}', '\u{2015}'])
        .skip(1)
        .any(|after_a_dash| {
            let word: String = after_a_dash
                .chars()
                .take_while(char::is_ascii_alphanumeric)
                .collect();
            word.len() > 1 && "wait".starts_with(&word)
        });
    if !lines.iter().all(|line| waited(line)) || waits_for_descendants {
        out.push(
            "does not wait on each process it starts with `$null = <it>.Handle` and then \
             `<it>.WaitForExit()`, and with no `-Wait` flag",
        );
    }
    if script.contains("Tee-Object") {
        out.push(
            "pipes into `Tee-Object`: a test process holding the pipe open would hang the step",
        );
    }
    if run_at.is_none() {
        out.push(
            "does not start `cargo-nextest.exe` once with the pinned archive, workspace remap, \
             `--color never`, and `--partition count:${{ matrix.partition }}`",
        );
    }
    let starts = script.to_ascii_lowercase().matches("start-process").count();
    let opens_whole = lines.first().copied() == Some(questions)
        && lines.get(1).copied() == Some(refusal.as_str())
        && lines.get(2).copied() == Some(paths);
    let extra_runner_invocation = lines.iter().enumerate().skip(3).any(|(index, line)| {
        let lower = line.to_ascii_lowercase();
        if lower.contains("cargo") {
            return true;
        }
        if Some(index) == run_at {
            lower.matches("$nextest").count() != 1 || lower.matches("nextest run").count() != 1
        } else {
            lower.contains("$nextest") || lower.contains("nextest run")
        }
    });
    if !opens_whole || starts != 1 || extra_runner_invocation {
        out.push(
            "is not the compiler check and path bindings on lines 1-3 followed by exactly one \
             `Start-Process` running nextest and no extra `cargo` or nextest invocation (so the \
             suite cannot run twice or recompile on the shard)",
        );
    }
    let after = |offset: usize| run_at.and_then(|at| lines.get(at + offset).copied());
    let reads_and_lists =
        after(1).is_some_and(|line| line.starts_with("try { $out_log = ") && line.contains(lists));
    if !reads_and_lists || after(2) != Some(catches) || after(3) != Some(exits.trim_end()) {
        out.push(
            "does not read output and list surviving `upstroke*` processes inside the `try` \
             whose `catch` keeps the suite's exit code, with that exit on the next line, so a \
             read/list failure can replace the suite's exit code",
        );
    }
    if !follows(lists, exits) || !follows(exits, throws) || !follows(throws, counts) {
        out.push(
            "does not list `upstroke*` processes before exiting on `$code` and throw for \
             survivors before counting passing tests",
        );
    }
    if !script.contains("if ($summary.Count -ne 1)")
        || !script.contains("if ($passed -lt ${{ matrix.floor }})")
    {
        out.push(
            "does not require exactly one nextest `Summary` line and hold `$passed` to \
             `${{ matrix.floor }}`",
        );
    }
    out
}

pub(super) fn the_windows_leg_counts_the_tests_it_ran() {
    let unmet = windows_suite_wait_complaints(WINDOWS_SHARD_WITNESS);
    assert!(
        unmet.is_empty(),
        "the Windows shard witness step:\n{}",
        unmet.join("\n")
    );
    let version = GOLDEN_IMAGE_TOOLCHAIN.replace('.', "\\.");
    for (variable, tool, asked) in [
        ("rustc", "rustc", "the compiler Cargo will run"),
        ("path_rustc", "rustc", "the `rustc` on the step's PATH"),
        ("cargo", "cargo", "the `cargo` on PATH"),
    ] {
        assert!(
            BUILD_ARCHIVE_WINDOWS.contains(&format!("${variable} -notmatch '^{tool} {version} '")),
            "the Windows build-archive step does not refuse {asked} being other than the pinned \
             `{GOLDEN_IMAGE_TOOLCHAIN}` before building the archive"
        );
    }
    assert!(
        BUILD_ARCHIVE_WINDOWS.find("-notmatch") < BUILD_ARCHIVE_WINDOWS.find("nextest archive"),
        "the Windows build compiler check comes after `nextest archive`"
    );
    assert!(
        WINDOWS_SHARD_WITNESS.contains(&format!("$path_rustc -notmatch '^rustc {version} '"))
            && WINDOWS_SHARD_WITNESS.contains(&format!("$cargo -notmatch '^cargo {version} '")),
        "the Windows shard step does not verify PATH `rustc` and `cargo` match \
         `{GOLDEN_IMAGE_TOOLCHAIN}`"
    );
    assert!(
        WINDOWS_SHARD_WITNESS.contains("if ($passed -lt ${{ matrix.floor }}) { throw "),
        "the Windows shard step does not refuse a count below `matrix.floor`"
    );
}

pub(super) fn the_windows_suite_checks_refuse_a_second_run_and_a_masked_exit() {
    let twice = "so the suite cannot run twice or recompile";
    let masked = "can replace the suite's exit code";
    let waits = "does not wait on each process it starts";
    let summary = "require exactly one nextest `Summary` line";
    let script = WINDOWS_SHARD_WITNESS;
    let clean = windows_suite_wait_complaints(script);
    assert!(
        clean.is_empty(),
        "the Windows shard witness step:\n{}",
        clean.join("\n")
    );
    let run_line = script
        .lines()
        .find(|line| line.contains("$suite = Start-Process"))
        .expect("shard witness has `$suite = Start-Process`");
    let questions_line = script
        .lines()
        .next()
        .expect("shard witness queries PATH rustc and cargo on line 1");
    let refusal_line = script
        .lines()
        .nth(1)
        .expect("shard witness refuses mismatched PATH rustc and cargo on line 2");
    let paths_line = script
        .lines()
        .nth(2)
        .expect("shard witness binds log, nextest, and archive paths on line 3");
    let replaced = |text: &str, from: &str, to: &str| -> String {
        assert_eq!(
            text.matches(from).count(),
            1,
            "shard witness does not hold `{from}` exactly once"
        );
        text.replacen(from, to, 1)
    };
    let unwrapped: String = script
        .lines()
        .filter(|line| !line.starts_with("catch { "))
        .map(|line| {
            let body = line
                .strip_prefix("try { ")
                .and_then(|body| body.strip_suffix(" }"));
            format!("{}\n", body.unwrap_or(line))
        })
        .collect();

    for (mutation, mutated, complaint) in [
        (
            "a cargo test run appended after the count",
            format!("{script}cargo test --all-targets --all-features\n"),
            twice,
        ),
        (
            "a second suite run spelled with capital `Cargo`",
            format!("{script}Cargo test --all-targets --all-features\n"),
            twice,
        ),
        (
            "a second suite run joined onto line 1's compiler query",
            replaced(
                script,
                questions_line,
                &format!("{questions_line}; cargo test --all-targets --all-features"),
            ),
            twice,
        ),
        (
            "a second suite run joined onto line 2's compiler refusal",
            replaced(
                script,
                refusal_line,
                &format!("{refusal_line}; cargo test --all-targets --all-features"),
            ),
            twice,
        ),
        (
            "a second Start-Process running nextest",
            format!("{script}{run_line}\n"),
            twice,
        ),
        (
            "a direct `& $Nextest Nextest Run` spelled with capitals prepended before the counted Start-Process",
            replaced(
                script,
                run_line,
                &format!("& $Nextest Nextest Run --profile ci\n{run_line}"),
            ),
            twice,
        ),
        (
            "a direct `& $nextest nextest run` prepended before the counted Start-Process",
            replaced(
                script,
                run_line,
                &format!(
                    "& $nextest nextest run --profile ci --archive-file \"$archive\" --workspace-remap \"$env:GITHUB_WORKSPACE\" --partition count:${{{{ matrix.partition }}}}\n{run_line}"
                ),
            ),
            twice,
        ),
        (
            "a direct Join-Path `cargo-nextest.exe` call prepended before the counted Start-Process",
            replaced(
                script,
                run_line,
                &format!(
                    "& (Join-Path $env:RUNNER_TEMP 'nextest-bin\\cargo-nextest.exe') nextest run --profile ci --archive-file \"$archive\" --workspace-remap \"$env:GITHUB_WORKSPACE\" --partition count:${{{{ matrix.partition }}}}\n{run_line}"
                ),
            ),
            twice,
        ),
        (
            "a direct `& $nextest nextest run` appended onto line 3's path bindings",
            replaced(
                script,
                paths_line,
                &format!("{paths_line}; & $nextest nextest run --profile ci"),
            ),
            twice,
        ),
        (
            "a second `& $nextest nextest run` appended onto the Start-Process line",
            replaced(
                script,
                run_line,
                &format!("{run_line}; & $nextest nextest run --profile ci"),
            ),
            twice,
        ),
        (
            "the `try`/`catch` removed around reading output and listing processes",
            unwrapped,
            masked,
        ),
        (
            "Start-Process given `-Wait`",
            replaced(
                script,
                "-NoNewWindow -PassThru",
                "-NoNewWindow -Wait -PassThru",
            ),
            waits,
        ),
        (
            "Start-Process given `-Wa`",
            replaced(
                script,
                "-NoNewWindow -PassThru",
                "-NoNewWindow -Wa -PassThru",
            ),
            waits,
        ),
        (
            "handle access dropped before WaitForExit",
            replaced(script, "$null = $suite.Handle; ", ""),
            waits,
        ),
        (
            "summary line count check removed",
            replaced(
                script,
                "if ($summary.Count -ne 1) { throw \"shard ${{ matrix.shard }} produced $($summary.Count) nextest summary lines, expected 1\" }\n",
                "",
            ),
            summary,
        ),
    ] {
        let complaints = windows_suite_wait_complaints(&mutated);
        assert!(
            matches!(complaints.as_slice(), [only] if only.contains(complaint)),
            "Windows shard witness with {mutation} did not draw the one complaint containing \
             `{complaint}`: {complaints:#?}"
        );
    }
}

pub(super) fn the_workflow_scope_rustflags_pin_refuses_weakening_and_every_override() {
    fn probe(header: &str, job_body: &str) -> String {
        format!("{header}jobs:\n  probe:\n{job_body}")
    }
    const PLAIN: &str = "    runs-on: ubuntu-latest\n    steps:\n      - run: cargo check\n";
    const PINNED: &str = "env:\n  RUSTFLAGS: -D warnings\n";

    let doc = parse_workflow(&ci_workflow_text()).expect(CI_WORKFLOW);
    let live = rustflags_complaints(&doc);
    assert!(
        live.is_empty(),
        "the real workflow does not satisfy the `{RUSTFLAGS_KEY}` contract:\n{}",
        live.join("\n")
    );

    let control = parse_workflow(&probe(PINNED, PLAIN)).expect("the control document parses");
    let refused_control = rustflags_complaints(&control);
    assert!(
        refused_control.is_empty(),
        "the conforming probe is refused, so no refusal below is evidence of anything:\n{}",
        refused_control.join("\n")
    );

    for (shape, document, code) in [
        ("no workflow `env:` at all", probe("", PLAIN), "rustflags"),
        (
            "an `env:` that binds other names but not this one",
            probe("env:\n  CARGO_TERM_COLOR: always\n", PLAIN),
            "rustflags",
        ),
        (
            "warnings allowed instead of denied",
            probe("env:\n  RUSTFLAGS: -A warnings\n", PLAIN),
            "rustflags",
        ),
        (
            "an allow appended after the deny, which every `contains` reading accepts",
            probe(
                "env:\n  RUSTFLAGS: -D warnings -A clippy::disallowed_methods\n",
                PLAIN,
            ),
            "rustflags",
        ),
        (
            "a value YAML does not read as a string",
            probe("env:\n  RUSTFLAGS: true\n", PLAIN),
            "rustflags",
        ),
        (
            "the encoded form at workflow scope, which Cargo reads first",
            probe(
                "env:\n  RUSTFLAGS: -D warnings\n  CARGO_ENCODED_RUSTFLAGS: ''\n",
                PLAIN,
            ),
            "rustflags",
        ),
        (
            "a job-level rebinding",
            probe(
                PINNED,
                "    runs-on: ubuntu-latest\n    env:\n      RUSTFLAGS: -A warnings\n    \
                 steps:\n      - run: cargo check\n",
            ),
            "rustflags-override",
        ),
        (
            "a job-level binding of the name Cargo prefers",
            probe(
                PINNED,
                "    runs-on: ubuntu-latest\n    env:\n      CARGO_ENCODED_RUSTFLAGS: ''\n    \
                 steps:\n      - run: cargo check\n",
            ),
            "rustflags-override",
        ),
        (
            "a step-level rebinding",
            probe(
                PINNED,
                "    runs-on: ubuntu-latest\n    steps:\n      - run: cargo check\n        \
                 env:\n          RUSTFLAGS: -A warnings\n",
            ),
            "rustflags-override",
        ),
        (
            "a step-level binding of the name Cargo prefers",
            probe(
                PINNED,
                "    runs-on: ubuntu-latest\n    steps:\n      - run: cargo check\n        \
                 env:\n          CARGO_ENCODED_RUSTFLAGS: ''\n",
            ),
            "rustflags-override",
        ),
        (
            "a job-level rebinding in lower case, which is `RUSTFLAGS` on Windows",
            probe(
                PINNED,
                "    runs-on: windows-latest\n    env:\n      rustflags: -A warnings\n    \
                 steps:\n      - run: cargo check\n",
            ),
            "rustflags-override",
        ),
        (
            "a step-level rebinding in mixed case",
            probe(
                PINNED,
                "    runs-on: windows-latest\n    steps:\n      - run: cargo check\n        \
                 env:\n          RustFlags: -A warnings\n",
            ),
            "rustflags-override",
        ),
        (
            "a case variant beside the pinned line at workflow scope",
            probe(
                "env:\n  RUSTFLAGS: -D warnings\n  Rustflags: -A warnings\n",
                PLAIN,
            ),
            "rustflags",
        ),
        (
            "the encoded name in lower case at workflow scope",
            probe(
                "env:\n  RUSTFLAGS: -D warnings\n  cargo_encoded_rustflags: ''\n",
                PLAIN,
            ),
            "rustflags",
        ),
        (
            "a bash write to the job environment file",
            probe(
                PINNED,
                "    runs-on: ubuntu-latest\n    steps:\n      - run: echo \
                 \"RUSTFLAGS=-A warnings\" >> \"$GITHUB_ENV\"\n",
            ),
            "rustflags-persisted",
        ),
        (
            "the same write through the `github.env` expression",
            probe(
                PINNED,
                "    runs-on: ubuntu-latest\n    steps:\n      - run: echo \
                 \"CARGO_ENCODED_RUSTFLAGS=\" >> ${{ github.env }}\n",
            ),
            "rustflags-persisted",
        ),
        (
            "the PowerShell form, which shares no syntax with the bash one",
            probe(
                PINNED,
                "    runs-on: windows-latest\n    steps:\n      - run: Add-Content -Path \
                 $env:GITHUB_ENV -Value \"RUSTFLAGS=-A warnings\"\n",
            ),
            "rustflags-persisted",
        ),
        (
            "the cmd form, where the file is reached as a percent variable",
            probe(
                PINNED,
                "    runs-on: windows-latest\n    steps:\n      - run: echo \
                 RUSTFLAGS=-A warnings>>%GITHUB_ENV%\n        shell: cmd\n",
            ),
            "rustflags-persisted",
        ),
        (
            "a heredoc, with the name and the redirection on different lines",
            probe(
                PINNED,
                "    runs-on: ubuntu-latest\n    steps:\n      - run: |\n          cat >> \
                 \"$GITHUB_ENV\" <<'EOF'\n          RUSTFLAGS=-A warnings\n          EOF\n",
            ),
            "rustflags-persisted",
        ),
        (
            "flags scoped to one command, with no env file in sight",
            probe(
                PINNED,
                "    runs-on: ubuntu-latest\n    steps:\n      - run: RUSTFLAGS=-A warnings \
                 cargo build\n",
            ),
            "rustflags-in-script",
        ),
    ] {
        let parsed = parse_workflow(&document).expect(shape);
        let complaints = rustflags_complaints(&parsed);
        let codes = complaint_codes(&complaints);
        assert!(
            codes.contains(code),
            "{shape} was not refused as `{code}`. Document:\n{document}\nComplaints: {:#?}",
            complaints
        );
    }

    for (shape, document) in [
        (
            "an unrelated variable whose name contains the guarded one",
            probe(
                "env:\n  RUSTFLAGS: -D warnings\n  RUSTFLAGS_EXTRA: -C debuginfo=0\n",
                PLAIN,
            ),
        ),
        (
            "an unrelated variable the guarded one is a prefix of, at job scope",
            probe(
                PINNED,
                "    runs-on: ubuntu-latest\n    env:\n      MY_RUSTFLAGS: -A warnings\n      \
                 RUST_FLAGS: -A warnings\n    steps:\n      - run: cargo check\n",
            ),
        ),
        (
            "a script that writes the env file without touching the policy",
            probe(
                PINNED,
                "    runs-on: ubuntu-latest\n    steps:\n      - run: echo \
                 \"CARGO_TERM_COLOR=never\" >> \"$GITHUB_ENV\"\n",
            ),
        ),
        (
            "a script naming a variable the guarded one is only a prefix of",
            probe(
                PINNED,
                "    runs-on: ubuntu-latest\n    steps:\n      - run: echo \
                 \"RUSTFLAGS_EXTRA=1\" >> \"$GITHUB_ENV\"\n",
            ),
        ),
    ] {
        let parsed = parse_workflow(&document).expect(shape);
        let complaints = rustflags_complaints(&parsed);
        assert!(
            complaints.is_empty(),
            "{shape} was refused, so this scan reads substrings rather than whole names. \
             Document:\n{document}\nComplaints: {complaints:#?}"
        );
    }
}

#[cfg(target_os = "linux")]
pub(super) const HOSTED: &str = "TEST_WINDOWS_HOSTED_RESULT";

#[cfg(target_os = "linux")]
const NOT_SUCCESS: [&str; 4] = ["failure", "cancelled", "skipped", "abandoned"];

#[cfg(target_os = "linux")]
pub(super) fn assert_aggregate_gate_matrix(
    gates: &[&str],
    passes: impl Fn(&[(&str, &str)]) -> bool,
) {
    let mut wrong = Vec::new();
    let heavy_gates: Vec<&str> = gates
        .iter()
        .copied()
        .filter(|name| {
            name.ends_with("_RESULT")
                && *name != "CLASSIFY_RESULT"
                && *name != "FINDINGS_GATES_RESULT"
        })
        .collect();
    assert!(
        heavy_gates.contains(&HOSTED) && heavy_gates.len() > 1,
        "the aggregate does not read the hosted Windows shards and sibling heavy gates: \
         {heavy_gates:?}"
    );

    for (event, mode) in [
        ("merge_group", "full"),
        ("push", "full"),
        ("pull_request", "full"),
        ("pull_request", ""),
        ("pull_request", "unknown"),
    ] {
        let mut env: Vec<(&str, &str)> = vec![
            ("EVENT_NAME", event),
            ("CLASSIFY_MODE", mode),
            ("CLASSIFY_RESULT", "success"),
            ("FINDINGS_GATES_RESULT", "skipped"),
        ];
        for gate in &heavy_gates {
            env.push((*gate, "success"));
        }
        if !passes(&env) {
            wrong.push(format!(
                "event={event} mode={mode}: classify and every heavy gate succeeded, but the \
                 aggregate failed"
            ));
        }
        for result in NOT_SUCCESS {
            let mut bad = env.clone();
            bad[2].1 = result;
            if passes(&bad) {
                wrong.push(format!(
                    "event={event} mode={mode}: CLASSIFY_RESULT={result} passed the aggregate"
                ));
            }
        }
        for gate in &heavy_gates {
            for result in NOT_SUCCESS {
                let mut bad = env.clone();
                for (k, v) in &mut bad {
                    if k == gate {
                        *v = result;
                    }
                }
                if passes(&bad) {
                    wrong.push(format!(
                        "event={event} mode={mode}: `{gate}` was `{result}` and every other \
                         gate succeeded: the aggregate passed"
                    ));
                }
            }
        }
    }

    for event in ["merge_group", "push"] {
        let mut env: Vec<(&str, &str)> = vec![
            ("EVENT_NAME", event),
            ("CLASSIFY_MODE", "findings_only"),
            ("CLASSIFY_RESULT", "success"),
            ("FINDINGS_GATES_RESULT", "success"),
        ];
        for gate in &heavy_gates {
            env.push((*gate, "skipped"));
        }
        if passes(&env) {
            wrong.push(format!(
                "event={event} with CLASSIFY_MODE=findings_only and skipped heavy gates \
                 passed the aggregate"
            ));
        }
    }

    let mut fast_env: Vec<(&str, &str)> = vec![
        ("EVENT_NAME", "pull_request"),
        ("CLASSIFY_MODE", "findings_only"),
        ("CLASSIFY_RESULT", "success"),
        ("FINDINGS_GATES_RESULT", "success"),
    ];
    for gate in &heavy_gates {
        fast_env.push((*gate, "skipped"));
    }
    if !passes(&fast_env) {
        wrong.push(
            "findings_only pull_request with classify+findings-gates green and heavy gates \
             skipped failed the aggregate"
                .to_owned(),
        );
    }
    for result in NOT_SUCCESS {
        let mut bad_classify = fast_env.clone();
        bad_classify[2].1 = result;
        if passes(&bad_classify) {
            wrong.push(format!(
                "findings_only pull_request: CLASSIFY_RESULT={result} passed the aggregate"
            ));
        }
        let mut bad_fg = fast_env.clone();
        bad_fg[3].1 = result;
        if passes(&bad_fg) {
            wrong.push(format!(
                "findings_only pull_request: FINDINGS_GATES_RESULT={result} passed the \
                 aggregate"
            ));
        }
    }
    for gate in &heavy_gates {
        for result in ["failure", "cancelled", "abandoned"] {
            let mut bad = fast_env.clone();
            for (k, v) in &mut bad {
                if k == gate {
                    *v = result;
                }
            }
            if passes(&bad) {
                wrong.push(format!(
                    "findings_only pull_request: `{gate}` was `{result}` and passed the \
                     aggregate"
                ));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "the aggregate does not enforce the full and findings_only gate contracts:\n{}",
        wrong.join("\n")
    );
}
