#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use super::cfg::{
    CFG_CENSUS_CONTROL, CFG_ESCAPES, CFG_GATE_FLOOR, CONTROL_GATES, CfgForm, CfgSite,
    NO_CI_RUNNER_COMPILES, WHOLE_FILE_TEST_MODULES, cfg_regions, compiled_by, parse_cfg,
};
use super::ci_model::{
    CI_TARGETS, CI_WORKFLOW, GOLDEN_IMAGE_TOOLCHAIN, LINUX_SHARD_FILTERS, MACOS_SHARD_FILTERS,
    MSRV_COMMAND, MSRV_JOB, OVERRIDING_REPO_FILES, RUSTFLAGS_KEY, TEMP_FOLDS_CASE_KEY,
    TEST_COMMAND, TEST_JOBS, TEST_SHARD_COMMAND, TEST_WINDOWS_HOSTED_JOB, WINDOWS_SHARD_FILTERS,
    WINDOWS_SHARD_FLOORS, WINDOWS_SHARD_WITNESS, WINDOWS_TEST_FLOOR,
};
use super::workflow::{
    WORKFLOW_ESCAPES, ci_msrv_job_complaints, ci_test_job_complaints,
    ci_test_windows_hosted_job_complaints, ci_windows_build_witness_complaints, ci_workflow_text,
    complaint_codes, cross_target, declared_msrv_toolchain, declared_rust_version, field,
    field_names, libtest_runs, mutate_workflow, parse_workflow, rustflags_complaints, scalar,
    shard_selections, steps_of, three_component, workflow_complaints,
};
use super::{repo_root, scanned_sources};

pub(super) fn the_workflow_parser_rejects_duplicate_keys_and_reads_on_as_a_string() {
    let clean = "jobs:\n  lint:\n    runs-on: ubuntu-latest\n";
    let parsed = parse_workflow(clean).expect("the control document parses");
    assert_eq!(
        field(&parsed, "jobs")
            .and_then(|jobs| field(jobs, "lint"))
            .and_then(|lint| scalar(lint, "runs-on")),
        Some("ubuntu-latest"),
        "the control parsed but did not read back"
    );

    for (shape, document) in [
        (
            "a duplicated top-level key",
            "jobs:\n  a: 1\njobs:\n  b: 2\n",
        ),
        (
            "a duplicated key inside a job",
            "jobs:\n  lint:\n    runs-on: ubuntu-latest\n    runs-on: windows-latest\n",
        ),
    ] {
        let refused = parse_workflow(document);
        assert!(
            refused.is_err(),
            "{shape} was accepted. Last-one-wins makes every structural equality in this \
             section read the winning entry while a mutation hides in the loser."
        );
    }

    let doc = parse_workflow(&ci_workflow_text()).expect(CI_WORKFLOW);
    assert!(
        field_names(&doc).contains("on"),
        "the workflow's `on:` key did not read back as the string `on`: {:?}",
        field_names(&doc)
    );
}

pub(super) fn the_workflow_shape_oracle_refuses_every_escape_the_ledger_names() {
    let text = ci_workflow_text();

    let doc = parse_workflow(&text).expect(CI_WORKFLOW);
    let clean = workflow_complaints(&doc);
    assert!(
        clean.is_empty(),
        "the unmutated workflow does not satisfy its own contract:\n{}",
        clean.join("\n")
    );

    let mut refused: BTreeSet<&str> = BTreeSet::new();
    for escape in WORKFLOW_ESCAPES {
        let mutated = mutate_workflow(&text, escape.job, escape.anchor, escape.replacement);
        assert_ne!(
            mutated, text,
            "{}: the mutation changed nothing, so it measures nothing",
            escape.name
        );
        let complaints = match parse_workflow(&mutated) {
            Ok(document) => workflow_complaints(&document),
            Err(error) => vec![error],
        };
        let codes = complaint_codes(&complaints);
        assert!(
            codes.contains(escape.refused_as),
            "{} was not refused as `{}` -- {}\nComplaints: {:#?}",
            escape.name,
            escape.refused_as,
            escape.escape,
            complaints
        );
        refused.insert(escape.name);
    }
    assert_eq!(
        refused.len(),
        WORKFLOW_ESCAPES.len(),
        "two escapes share a name, so one of them was never measured"
    );
}

pub(super) fn the_workflow_that_runs_these_tests_installs_the_compiler_they_need() {
    let doc = parse_workflow(&ci_workflow_text()).expect(CI_WORKFLOW);
    let complaints = ci_test_job_complaints(&doc);
    assert!(
        complaints.is_empty(),
        "the test jobs do not run these fixtures the way they need:\n{}",
        complaints.join("\n")
    );
    assert_eq!(
        TEST_SHARD_COMMAND,
        format!("{TEST_COMMAND} -- ${{{{ matrix.tests }}}}"),
        "the test jobs' suite step is not `{TEST_COMMAND}` with the leg's `matrix.tests` \
         handed to libtest and nothing else, so what a leg runs over its selection is not the \
         command the Windows shards run"
    );
    let jobs: Vec<(&str, &str)> = TEST_JOBS.iter().map(|row| (row.id, row.runner)).collect();
    assert_eq!(
        jobs,
        [
            ("test-linux", "ubuntu-latest"),
            ("test-macos", "macos-latest")
        ],
        "the test jobs are not one job per platform that hosts tests, Linux first"
    );
    for row in &TEST_JOBS {
        let folds = if row.runner == "macos-latest" {
            "1"
        } else {
            ""
        };
        assert_eq!(
            row.step_env,
            [(TEMP_FOLDS_CASE_KEY, folds)],
            "`{}`'s pinned step map is not the case-fold declaration its platform's legs received \
             before the split: `1` where the runner's temporary directory folds case, on \
             `macos-latest`, and the empty string where it does not, on `ubuntu-latest`",
            row.id
        );
    }
}

pub(super) fn the_hosted_windows_leg_still_links_every_test_binary() {
    let doc = parse_workflow(&ci_workflow_text()).expect(CI_WORKFLOW);
    let complaints = ci_windows_build_witness_complaints(&doc);
    assert!(
        complaints.is_empty(),
        "no hosted leg code-generates and links the Windows tree the way the contract pins:\n{}",
        complaints.join("\n")
    );
}

pub(super) fn no_repository_file_overrides_what_ci_compiles_or_runs() {
    let root = repo_root();
    let present: Vec<&str> = OVERRIDING_REPO_FILES
        .iter()
        .copied()
        .filter(|name| root.join(name).exists())
        .collect();
    assert!(
        present.is_empty(),
        "these files outrank `{CI_WORKFLOW}` and this contract reads only the workflow: \
         {present:?}. A toolchain file replaces the compiler every leg runs; a Cargo config \
         can bind a target runner that reports success without executing a test binary. \
         Adding one is a deliberate act: extend this contract in the same change."
    );
    let manifest: toml::Value =
        toml::from_str(&fs::read_to_string(root.join("Cargo.toml")).expect("Cargo.toml"))
            .expect("Cargo.toml parses");
    assert!(
        manifest.get("workspace").is_none(),
        "Cargo.toml declares a workspace, so `--all-targets --all-features` no longer selects \
         this crate: `default-members` decides, and a member with no tests makes every CI \
         command succeed without running this suite."
    );
}

pub(super) fn host_unit_complaints(root: &Path) -> Vec<String> {
    let manifest: toml::Value =
        toml::from_str(&fs::read_to_string(root.join("Cargo.toml")).expect("Cargo.toml"))
            .expect("Cargo.toml parses");
    let build = manifest
        .get("package")
        .and_then(|package| package.get("build"));
    let build_disabled = build.and_then(toml::Value::as_bool) == Some(false);
    let mut complaints = Vec::new();
    if root.join("build.rs").exists() && !build_disabled {
        complaints.push(
            "a `build.rs` file at the package root, which Cargo builds as a build script \
             because `[package] build` is not `false`"
                .to_owned(),
        );
    }
    if let Some(value) = build.filter(|_| !build_disabled) {
        complaints.push(format!(
            "`[package] build = {value}`, which names a build script"
        ));
    }
    for key in ["proc-macro", "proc_macro"] {
        let declared = manifest
            .get("lib")
            .and_then(|lib| lib.get(key))
            .and_then(toml::Value::as_bool);
        if declared == Some(true) {
            complaints.push(format!(
                "`[lib] {key} = true`, which makes the library a procedural macro crate"
            ));
        }
    }
    for key in ["crate-type", "crate_type"] {
        let names_proc_macro = manifest
            .get("lib")
            .and_then(|lib| lib.get(key))
            .and_then(toml::Value::as_array)
            .is_some_and(|kinds| kinds.iter().any(|kind| kind.as_str() == Some("proc-macro")));
        if names_proc_macro {
            complaints.push(format!(
                "`[lib] {key} = [\"proc-macro\", ...]` names `proc-macro`, which makes the \
                 library a procedural macro crate"
            ));
        }
    }
    if manifest.get("workspace").is_some() {
        complaints.push(
            "a `[workspace]` table, so another member of the workspace could be a host unit"
                .to_owned(),
        );
    }
    complaints
}

pub(super) fn no_repository_file_adds_a_host_unit_the_macos_cross_checks_cannot_reach() {
    let complaints = host_unit_complaints(&repo_root());
    assert!(
        complaints.is_empty(),
        "the package declares a host unit: {}. Only `lint (macos)` runs on Linux, with \
         `--target aarch64-apple-darwin`; the macOS `msrv` entry is native. So a host unit (a \
         build script or a proc-macro) is linted for the Linux host and its macOS branches are \
         never linted; adding one requires restoring a native `macos-latest` Clippy leg in the \
         same change (finding `PR412-MACOS-HOST-UNITS-UNLINTED`).",
        complaints.join("; ")
    );
}

const WINDOWS_SUITE_TIMES: &str = "-Z unstable-options --report-time";

fn windows_suite_build_arguments() -> String {
    let (program, arguments) = TEST_COMMAND
        .split_once(' ')
        .expect("the pinned test command is a program and its arguments");
    format!(
        "-FilePath {program} -ArgumentList '{arguments} --no-run \
         --message-format=json-render-diagnostics' "
    )
}

fn windows_suite_build() -> String {
    format!(
        "$build = Start-Process {}-NoNewWindow -PassThru -RedirectStandardOutput $built \
         -RedirectStandardError $err; $null = $build.Handle; $build.WaitForExit(); \
         $code = $build.ExitCode",
        windows_suite_build_arguments()
    )
}

fn windows_suite_start(selection: &str) -> String {
    format!(
        "$env:RUSTC_BOOTSTRAP = '1'; foreach ($h in $harnesses) {{ $suite = Start-Process \
         -FilePath $h -ArgumentList '{selection} {WINDOWS_SUITE_TIMES}' -NoNewWindow -PassThru \
         -RedirectStandardOutput \"$out.part\" -RedirectStandardError \"$err.part\"; \
         $null = $suite.Handle; $suite.WaitForExit(); $code = $suite.ExitCode; try {{ Get-Content \
         \"$out.part\" | Add-Content $out }} catch {{ \"copying the output of $h failed: $_\"; \
         if ($code -eq 0) {{ throw }} }}; try {{ Get-Content \"$err.part\" | Add-Content $err }} \
         catch {{ \"copying the errors of $h failed: $_\"; if ($code -eq 0) {{ throw }} }}; \
         if ($code -ne 0) {{ break }} }}"
    )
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
    let questions = "$rustc = ((cargo rustc -q --lib -- --version) | Out-String).Trim(); $path_rustc = ((rustc --version) | Out-String).Trim(); $cargo = ((cargo --version) | Out-String).Trim()";
    let version = GOLDEN_IMAGE_TOOLCHAIN.replace('.', "\\.");
    let refusal = format!(
        "if ($rustc -notmatch '^rustc {version} ' -or $path_rustc -notmatch '^rustc {version} ' \
         -or $cargo -notmatch '^cargo {version} ') {{ throw \"the suite would run on '$rustc' \
         (Cargo's compiler), '$path_rustc' (PATH's rustc) and '$cargo', not the image's \
         {GOLDEN_IMAGE_TOOLCHAIN}: a compiler was chosen by something other than this \
         workflow\" }}"
    );
    let catches = "catch { if ($code -ne 0) { \"reading the suite's output or listing the processes it left failed: $_\" } else { throw } }";
    let builds = "$build = Start-Process ";
    let build_exits = "if ($code -ne 0) { try { Get-Content $err } catch { \"reading the build's errors failed: $_\" }; exit $code }";
    let collects = "$harnesses = @(Get-Content $built | ForEach-Object { $_ | ConvertFrom-Json } | Where-Object { $_.reason -ceq 'compiler-artifact' -and $_.profile.test -and $_.executable } | ForEach-Object { $_.executable }); if ($harnesses.Count -eq 0) { throw \"Cargo built no test harness, so this shard would run nothing\" }";
    let bootstraps = "$env:RUSTC_BOOTSTRAP = '1'; ";
    let runs = "$suite = Start-Process ";
    let stops = "$suite.WaitForExit(); $code = $suite.ExitCode; try { Get-Content \"$out.part\" | Add-Content $out } catch { \"copying the output of $h failed: $_\"; if ($code -eq 0) { throw } }; try { Get-Content \"$err.part\" | Add-Content $err } catch { \"copying the errors of $h failed: $_\"; if ($code -eq 0) { throw } }; if ($code -ne 0) { break } }\n";
    let lines: Vec<&str> = script.lines().collect();
    let line_of = |text: &str| lines.iter().position(|line| line.contains(text));
    let build_at = line_of(builds);
    let run_at = line_of(runs);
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
             `<it>.WaitForExit()`, and with nothing else: without the handle taken first, \
             `ExitCode` can read empty once the process has exited, and `Start-Process -Wait`, \
             however abbreviated, waits for the process's descendants too, so a test process \
             left running would hold the step open",
        );
    }
    if script.contains("Tee-Object") {
        out.push(
            "pipes into `Tee-Object`: a pipeline ends when every process holding its pipe has \
             ended, so a test process that outlives the suite with that pipe in hand holds \
             the step open after the last result line",
        );
    }
    let builds_whole = build_at.is_some_and(|at| {
        lines[at].contains(&format!("{builds}{}", windows_suite_build_arguments()))
            && lines[at].ends_with("; $code = $build.ExitCode")
            && lines.get(at + 1).copied() == Some(build_exits)
    });
    if !builds_whole {
        out.push(
            "does not build the test harnesses with `cargo test --all-targets --all-features \
             --no-run`, its messages written as JSON, and, on the next line when the build \
             fails, read the build's errors in a `try` and exit with Cargo's code: without \
             `--no-run` Cargo runs the whole suite itself, with no times, before the harnesses \
             run the shard again, a build that failed after it linked some harnesses runs those \
             and can pass, and a read of the errors that fails outside a `try` ends the step \
             with PowerShell's error, not Cargo's code",
        );
    }
    let sets_bootstrap: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.to_ascii_lowercase().contains("rustc_bootstrap"))
        .map(|(index, _)| index)
        .collect();
    let bootstraps_after_the_build = build_at.is_some_and(|at| {
        !sets_bootstrap.is_empty() && sets_bootstrap.iter().all(|line| *line > at)
    }) && follows(bootstraps, runs);
    if !bootstraps_after_the_build {
        out.push(
            "does not set `RUSTC_BOOTSTRAP` only after the line that builds the harnesses and \
             before it starts them: set on that line or before it, it reaches Cargo and every \
             compiler Cargo runs, and the build is not the one the other legs make",
        );
    }
    let collected = run_at
        .and_then(|at| at.checked_sub(1))
        .and_then(|at| lines.get(at).copied())
        == Some(collects);
    if !collected {
        out.push(
            "does not collect, on the line before it starts them, every test harness Cargo's \
             build reported, and refuse to go on with none, so a shard can run some of its \
             harnesses, or none, and still be judged by its count",
        );
    }
    let timed = run_at.is_some_and(|at| {
        lines[at]
            .split_once(runs)
            .and_then(|(_, start)| start.split_once("-ArgumentList '"))
            .and_then(|(_, listed)| listed.split_once('\''))
            .is_some_and(|(arguments, _)| arguments.ends_with(&format!(" {WINDOWS_SUITE_TIMES}")))
    });
    if !timed {
        out.push(
            "does not hand each test harness `-Z unstable-options --report-time` after the \
             leg's selection, so the shard reports no test's time",
        );
    }
    if !follows(stops, exits) || !follows(exits, counts) {
        out.push(
            "does not stop at the first test harness that fails and exit with that harness's \
             code before it counts, having kept the code as `WaitForExit()` returns and only \
             then copied the harness's two outputs, each in a `try` whose `catch` throws only \
             for a harness that passed: the text from `WaitForExit()` to the loop's end is read \
             whole and must come before the exit line, or a failed harness is judged by its \
             count, by the code of a harness that ran after it, or by a failed copy's error, \
             its own code never kept and its errors never printed",
        );
    }
    if !follows(lists, exits) || !follows(exits, throws) || !follows(throws, counts) {
        out.push(
            "does not list the `upstroke*` processes left running before it exits with the \
             suite's code and throw for them after, so a test that leaves a process running \
             passes unreported",
        );
    }
    let holds_cargo = |line: &str| {
        line.replace("Cargo compiled the harnesses", "")
            .replace("Cargo built no test harness", "")
            .to_ascii_lowercase()
            .matches("cargo")
            .count()
    };
    let opens_whole = lines.first().copied() == Some(questions)
        && lines.get(1).copied() == Some(refusal.as_str());
    let holding_cargo: Vec<(usize, usize)> = lines
        .iter()
        .enumerate()
        .skip(2)
        .map(|(index, line)| (index, holds_cargo(line)))
        .filter(|(_, held)| *held > 0)
        .collect();
    let cargo_builds_alone = build_at.is_some_and(|at| holding_cargo == [(at, 1)]);
    let starts = script.to_ascii_lowercase().matches("start-process").count();
    if !opens_whole || !cargo_builds_alone || starts != 2 {
        out.push(
            "is not the compiler questions on line 1 and their refusal on line 2, each whole, and \
             after them `cargo`, in any letter case, once on the one line that starts the build \
             and on no other, with two processes started in all, the build and each harness in \
             turn: a `cargo` on any other line can run the suite again, or run under \
             `RUSTC_BOOTSTRAP` once the loop has set it, so the suite can run twice and be \
             counted from either run",
        );
    }
    let after = |offset: usize| run_at.and_then(|at| lines.get(at + offset).copied());
    let reads_and_lists = after(1)
        .is_some_and(|line| line.starts_with("try { Get-Content $err; ") && line.contains(lists));
    if !reads_and_lists || after(2) != Some(catches) || after(3) != Some(exits.trim_end()) {
        out.push(
            "does not read the suite's output and list the processes it left inside the `try` \
             whose `catch` keeps the suite's code, with that code's exit on the next line, so a \
             failure while reading the output or listing processes can replace the suite's exit \
             code",
        );
    }
    out
}

pub(super) fn the_windows_leg_counts_the_tests_it_ran() {
    let build = windows_suite_build();
    let one_shard = windows_suite_start("${{ matrix.tests }}");
    let carried = |pinned: &str| {
        WINDOWS_SHARD_WITNESS
            .lines()
            .filter(|line| *line == pinned)
            .count()
    };
    assert_eq!(
        carried(&build),
        1,
        "the shards' suite step does not build the harnesses with `{TEST_COMMAND} --no-run` \
         as a process, on exactly one line, so Cargo runs the suite itself, or builds a suite \
         the other legs do not"
    );
    assert_eq!(
        carried(&one_shard),
        1,
        "the shards' suite step does not start each test harness Cargo built as a process, \
         with the leg's `matrix.tests` handed to libtest and then `{WINDOWS_SUITE_TIMES}` and \
         nothing else, on exactly one line, so a shard does not run its share of the suite the \
         other legs run"
    );
    let unmet = windows_suite_wait_complaints(WINDOWS_SHARD_WITNESS);
    assert!(
        unmet.is_empty(),
        "the shards' suite step:\n{}",
        unmet.join("\n")
    );
    let version = GOLDEN_IMAGE_TOOLCHAIN.replace('.', "\\.");
    for (variable, tool, asked) in [
        ("rustc", "rustc", "the compiler Cargo will run"),
        ("path_rustc", "rustc", "the `rustc` on the step's PATH"),
        ("cargo", "cargo", "the `cargo` on PATH"),
    ] {
        assert!(
            WINDOWS_SHARD_WITNESS.contains(&format!("${variable} -notmatch '^{tool} {version} '")),
            "the shards' suite step does not refuse {asked} being other than the pinned \
             `{GOLDEN_IMAGE_TOOLCHAIN}` before running the suite, so a leg can run the suite on \
             a compiler the install did not select with every pin matching"
        );
    }
    assert!(
        WINDOWS_SHARD_WITNESS.find("-notmatch") < WINDOWS_SHARD_WITNESS.find(&build),
        "the compiler check comes after the build, so the suite has already been built on the \
         wrong compiler by the time the step refuses"
    );
    let floor = WINDOWS_SHARD_WITNESS.lines().nth(12);
    let refuses = "if ($passed -lt ${{ matrix.floor }}) { throw ";
    assert!(
        floor.is_some_and(|line| line.starts_with(refuses)),
        "line 13 of the shards' suite step, {floor:?}, does not refuse a count below the leg's \
         `matrix.floor`, so the floors the oracle holds the matrix to are floors no leg tests"
    );
}

pub(super) fn the_windows_suite_checks_refuse_a_second_run_and_a_masked_exit() {
    let twice = "so the suite can run twice and be counted from either run";
    let masked = "can replace the suite's exit code";
    let waits = "does not wait on each process it starts";
    let builds = "does not build the test harnesses with";
    let bootstraps = "does not set `RUSTC_BOOTSTRAP` only after the line that builds";
    let collects = "does not collect, on the line before it starts them";
    let times = "`-Z unstable-options --report-time` after the";
    let stops = "does not stop at the first test harness that fails";
    let home = "the shards'";
    let script = WINDOWS_SHARD_WITNESS;
    let clean = windows_suite_wait_complaints(script);
    assert!(
        clean.is_empty(),
        "{home} suite step, as the workflow runs it:\n{}",
        clean.join("\n")
    );
    let line_with = |text: &str| {
        script
            .lines()
            .find(|line| line.contains(text))
            .unwrap_or_else(|| panic!("{home} suite step has no line holding `{text}`"))
    };
    let build = line_with("$build = Start-Process");
    let run = line_with("$suite = Start-Process");
    let replaced = |text: &str, from: &str, to: &str| -> String {
        assert_eq!(
            text.matches(from).count(),
            1,
            "{home} suite step does not hold `{from}` exactly once, so the mutation that \
             replaces it measures nothing"
        );
        text.replacen(from, to, 1)
    };
    let unhoisted = replaced(script, "$env:RUSTC_BOOTSTRAP = '1'; foreach", "foreach");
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
    assert!(
        unwrapped.lines().count() + 1 == script.lines().count()
            && unwrapped.lines().nth(7).is_some_and(|line| {
                line.starts_with("Get-Content $err; $log = Get-Content $out; $log; $left = ")
            }),
        "{home} suite step has no `try` on line 8 and `catch` on line 9 to remove, so the \
         mutation below that removes them is not the one it is named for:\n{unwrapped}"
    );
    let indirect = "& (($cargo -split ' ')[0]) test --all-targets --all-features";
    let joined_to = |line: usize| -> String {
        script
            .lines()
            .enumerate()
            .map(|(index, text)| {
                if index == line {
                    format!("{text}; {indirect}\n")
                } else {
                    format!("{text}\n")
                }
            })
            .collect()
    };
    for (mutation, mutated, complaint) in [
        (
            "the suite run again on a line after the count",
            format!("{script}{TEST_COMMAND}\n"),
            twice,
        ),
        (
            "the suite run again on the compiler questions' line",
            script.replacen('\n', &format!("; {TEST_COMMAND}\n"), 1),
            twice,
        ),
        (
            "the suite run again by a `Cargo` spelled with a capital",
            format!("{script}{}\n", TEST_COMMAND.replacen("cargo", "Cargo", 1)),
            twice,
        ),
        (
            "a second copy of the line that builds the harnesses",
            format!("{script}{build}\n"),
            twice,
        ),
        (
            "a second copy of the line that runs the harnesses",
            format!("{script}{run}\n"),
            twice,
        ),
        (
            "the suite run again by `cargo` once `RUSTC_BOOTSTRAP` is set, on the line that \
             sets it",
            replaced(
                script,
                "$env:RUSTC_BOOTSTRAP = '1'; ",
                &format!("$env:RUSTC_BOOTSTRAP = '1'; {TEST_COMMAND}; "),
            ),
            twice,
        ),
        (
            "the suite run again through `$cargo`, on a last line",
            format!("{script}{indirect}\n"),
            twice,
        ),
        (
            "the suite run again through `$cargo`, joined to the compiler questions' line",
            joined_to(0),
            twice,
        ),
        (
            "the suite run again through `$cargo`, joined to the refusal's line",
            joined_to(1),
            twice,
        ),
        (
            "the `try` and its `catch` removed from around the reading and the listing",
            unwrapped,
            masked,
        ),
        (
            "the harnesses waited on with `-Wait` as well",
            replaced(
                script,
                "-NoNewWindow -PassThru -RedirectStandardOutput \"$out.part\"",
                "-NoNewWindow -Wait -PassThru -RedirectStandardOutput \"$out.part\"",
            ),
            waits,
        ),
        (
            "the build waited on with `-Wa`, which abbreviates `-Wait`, as well",
            replaced(
                script,
                "-RedirectStandardOutput $built",
                "-Wa -RedirectStandardOutput $built",
            ),
            waits,
        ),
        (
            "the harness waited on without its handle taken first",
            replaced(script, "$null = $suite.Handle; ", ""),
            waits,
        ),
        (
            "the build started without `--no-run`",
            replaced(script, " --no-run", ""),
            builds,
        ),
        (
            "the build's failure not exited on",
            replaced(
                script,
                "if ($code -ne 0) { try { Get-Content $err } catch { \"reading the build's errors \
                 failed: $_\" }; exit $code }\n",
                "",
            ),
            builds,
        ),
        (
            "the build's errors read outside a `try`",
            replaced(
                script,
                "if ($code -ne 0) { try { Get-Content $err } catch { \"reading the build's errors \
                 failed: $_\" }; exit $code }\n",
                "if ($code -ne 0) { Get-Content $err; exit $code }\n",
            ),
            builds,
        ),
        (
            "`RUSTC_BOOTSTRAP` set on the line before the build",
            replaced(
                &unhoisted,
                "$out = Join-Path",
                "$env:RUSTC_BOOTSTRAP = '1'; $out = Join-Path",
            ),
            bootstraps,
        ),
        (
            "`RUSTC_BOOTSTRAP` set on the build's own line, before the build",
            replaced(
                &unhoisted,
                "$build = Start-Process",
                "$env:RUSTC_BOOTSTRAP = '1'; $build = Start-Process",
            ),
            bootstraps,
        ),
        (
            "the refusal of an empty collection of harnesses removed",
            replaced(
                script,
                "; if ($harnesses.Count -eq 0) { throw \"Cargo built no test harness, so this \
                 shard would run nothing\" }",
                "",
            ),
            collects,
        ),
        (
            "the harnesses started without `-Z unstable-options --report-time`",
            replaced(script, " -Z unstable-options --report-time'", "'"),
            times,
        ),
        (
            "the loop going on past a harness that failed",
            replaced(script, "; if ($code -ne 0) { break } }", " }"),
            stops,
        ),
        (
            "the loop stopping at a failed harness without keeping its code",
            replaced(
                &replaced(script, "$code = $suite.ExitCode; ", ""),
                "if ($code -ne 0) { break } }",
                "if ($suite.ExitCode -ne 0) { break } }",
            ),
            stops,
        ),
        (
            "the harness's code kept only after its two outputs are copied",
            replaced(
                &replaced(script, "$code = $suite.ExitCode; ", ""),
                "; if ($code -ne 0) { break } }",
                "; $code = $suite.ExitCode; if ($code -ne 0) { break } }",
            ),
            stops,
        ),
        (
            "the harness's standard output copied outside a `try` of its own",
            replaced(
                script,
                "try { Get-Content \"$out.part\" | Add-Content $out } catch { \"copying the \
                 output of $h failed: $_\"; if ($code -eq 0) { throw } }",
                "Get-Content \"$out.part\" | Add-Content $out",
            ),
            stops,
        ),
    ] {
        let complaints = windows_suite_wait_complaints(&mutated);
        assert!(
            matches!(complaints.as_slice(), [only] if only.contains(complaint)),
            "{home} suite step with {mutation} did not draw the one complaint that says \
             `{complaint}`: {complaints:#?}"
        );
    }
}

pub(super) fn the_hosted_windows_shards_run_the_suite_on_the_compiler_they_install() {
    let doc = parse_workflow(&ci_workflow_text()).expect(CI_WORKFLOW);
    let complaints = ci_test_windows_hosted_job_complaints(&doc);
    assert!(
        complaints.is_empty(),
        "the Windows suite's hosted shards do not match the contract:\n{}",
        complaints.join("\n")
    );
    let installed: Vec<&str> = field(&doc, "jobs")
        .and_then(|jobs| field(jobs, TEST_WINDOWS_HOSTED_JOB))
        .map(steps_of)
        .unwrap_or_default()
        .iter()
        .filter_map(|step| field(step, "with").and_then(|with| scalar(with, "toolchain")))
        .collect();
    let version = GOLDEN_IMAGE_TOOLCHAIN.replace('.', "\\.");
    assert!(
        installed == [GOLDEN_IMAGE_TOOLCHAIN]
            && WINDOWS_SHARD_WITNESS.contains(&format!("$rustc -notmatch '^rustc {version} '")),
        "the shards install {installed:?} where their suite step asserts \
         `{GOLDEN_IMAGE_TOOLCHAIN}`, so the suite does not run on the compiler the job installs"
    );
}

pub(super) fn the_shard_tables_run_every_test_in_exactly_one_shard() {
    let windows = shard_selections(&WINDOWS_SHARD_FILTERS);
    let macos = shard_selections(&MACOS_SHARD_FILTERS);
    let linux = shard_selections(&LINUX_SHARD_FILTERS);
    for (table, selections, filters, shards) in [
        ("Windows", &windows, WINDOWS_SHARD_FILTERS.as_slice(), 22),
        ("macOS", &macos, MACOS_SHARD_FILTERS.as_slice(), 12),
        ("Linux", &linux, LINUX_SHARD_FILTERS.as_slice(), 5),
    ] {
        assert_eq!(
            selections.len(),
            shards,
            "the {table} table yields {} shards, not {shards}: one for each filter list and a \
             last one for every test no list selects",
            selections.len()
        );
        assert_eq!(
            selections.first().map(String::as_str),
            filters.first().map(|first| first.join(" ")).as_deref(),
            "the {table} table's first shard's libtest arguments are not its first filter list, \
             space-separated, with no skip"
        );
    }
    let windows_filters: Vec<&str> = WINDOWS_SHARD_FILTERS
        .iter()
        .flat_map(|list| list.iter().copied())
        .collect();
    assert_eq!(
        windows_filters.len(),
        109,
        "the Windows table holds {} filters, not 109",
        windows_filters.len()
    );
    assert_eq!(
        windows.last().map(String::as_str),
        Some(
            windows_filters
                .iter()
                .map(|filter| format!("--skip {filter}"))
                .collect::<Vec<String>>()
                .join(" ")
                .as_str()
        ),
        "the last Windows shard's libtest arguments are not exactly a `--skip` for each of the \
         table's filters in order: each shard's are its own filters and a `--skip` for every \
         filter of every shard before it, and the last shard's are only the skips"
    );
    assert_eq!(
        linux,
        [
            "effects::tests::every_pr6_refusal_st16_variant_and_invariant_clause_names_a_test_or_an_owner engine::topology::coordinator::tests::interleaving:: engine::topology::recover:: workspace_manager::tests::s workspace::",
            "engine::topology::coordinator::tests::a_g engine::topology::coordinator::tests::a_r workspace_manager::tests::t runner::contract:: topology::census:: --skip effects::tests::every_pr6_refusal_st16_variant_and_invariant_clause_names_a_test_or_an_owner --skip engine::topology::coordinator::tests::interleaving:: --skip engine::topology::recover:: --skip workspace_manager::tests::s --skip workspace::",
            "engine::topology::attempt:: workspace_manager::tests::r runner::container:: engine::tests:: --skip effects::tests::every_pr6_refusal_st16_variant_and_invariant_clause_names_a_test_or_an_owner --skip engine::topology::coordinator::tests::interleaving:: --skip engine::topology::recover:: --skip workspace_manager::tests::s --skip workspace:: --skip engine::topology::coordinator::tests::a_g --skip engine::topology::coordinator::tests::a_r --skip workspace_manager::tests::t --skip runner::contract:: --skip topology::census::",
            "engine::topology::coordinator::tests::a_p engine::topology::coordinator::tests::a_s workspace_manager::tests::a workspace_manager::tests::e workspace_manager::tests::n --skip effects::tests::every_pr6_refusal_st16_variant_and_invariant_clause_names_a_test_or_an_owner --skip engine::topology::coordinator::tests::interleaving:: --skip engine::topology::recover:: --skip workspace_manager::tests::s --skip workspace:: --skip engine::topology::coordinator::tests::a_g --skip engine::topology::coordinator::tests::a_r --skip workspace_manager::tests::t --skip runner::contract:: --skip topology::census:: --skip engine::topology::attempt:: --skip workspace_manager::tests::r --skip runner::container:: --skip engine::tests::",
            "--skip effects::tests::every_pr6_refusal_st16_variant_and_invariant_clause_names_a_test_or_an_owner --skip engine::topology::coordinator::tests::interleaving:: --skip engine::topology::recover:: --skip workspace_manager::tests::s --skip workspace:: --skip engine::topology::coordinator::tests::a_g --skip engine::topology::coordinator::tests::a_r --skip workspace_manager::tests::t --skip runner::contract:: --skip topology::census:: --skip engine::topology::attempt:: --skip workspace_manager::tests::r --skip runner::container:: --skip engine::tests:: --skip engine::topology::coordinator::tests::a_p --skip engine::topology::coordinator::tests::a_s --skip workspace_manager::tests::a --skip workspace_manager::tests::e --skip workspace_manager::tests::n",
        ],
        "the Linux shards' libtest arguments are not the five written out here"
    );
    let unsharded = shard_selections(&[]);
    assert_eq!(
        unsharded,
        [""],
        "a table with no filter is not one shard with no arguments, which is the whole suite"
    );

    for (name, windows_shard, macos_shard, linux_shard) in [
        (
            "engine::topology::coordinator::tests::a_pipeline_is_served_while_an_intent_removals_repair_plan_waits_on_a_torn_registration",
            16,
            10,
            4,
        ),
        (
            "engine::topology::coordinator::tests::a_registry_refusal_after_two_paid_passes_is_recorded_with_both_at_width_one",
            1,
            2,
            2,
        ),
        (
            "engine::topology::coordinator::tests::a_budget_stop_drains",
            22,
            12,
            5,
        ),
        (
            "engine::topology::coordinator::tests::halt_cancels_in_flight_attempt_at_width_three",
            6,
            12,
            5,
        ),
        (
            "engine::topology::coordinator::tests::interleaving::a_budget_stop_under_every_seed",
            19,
            7,
            1,
        ),
        (
            "engine::topology::recover::tests::kill_after_report_before_each_cleanup_step_before_the_effect",
            12,
            7,
            1,
        ),
        (
            "engine::topology::attempt::tests::kill_after_the_snapshot_intent_before_its_worktree_is_reclaimed",
            17,
            10,
            3,
        ),
        ("engine::tests::host_acceptance_record", 22, 12, 3),
        (
            "engine::tests::a_kept_pin_is_written_whatever_head_is_when_the_snapshot_is_refused",
            14,
            3,
            3,
        ),
        (
            "runner::container::tests::container_capability_record",
            5,
            8,
            3,
        ),
        (
            "workspace_manager::tests::engine::a_name_with_a_filter_inside_it",
            2,
            6,
            4,
        ),
        (
            "workspace_manager::tests::a_reservation_is_released",
            9,
            10,
            4,
        ),
        (
            "effects::tests::the_workflow_shape_oracle_refuses_every_escape_the_ledger_names",
            22,
            12,
            5,
        ),
        ("tests::a_test_of_the_binary_harness", 22, 12, 5),
    ] {
        for (table, selections, expected) in [
            ("Windows", &windows, windows_shard),
            ("macOS", &macos, macos_shard),
            ("Linux", &linux, linux_shard),
            ("empty", &unsharded, 1),
        ] {
            let running: Vec<usize> = selections
                .iter()
                .enumerate()
                .filter(|(_, selection)| libtest_runs(selection, name))
                .map(|(index, _)| index + 1)
                .collect();
            assert_eq!(
                running,
                [expected],
                "`{name}` runs in shards {running:?} of the {table} table, not in shard \
                 {expected} alone. A test no shard runs is one the sharded suite never executes \
                 while every shard reports success, and a test two shards run is run twice."
            );
        }
    }

    for (table, lists) in [
        ("WINDOWS_SHARD_FILTERS", WINDOWS_SHARD_FILTERS.as_slice()),
        ("MACOS_SHARD_FILTERS", MACOS_SHARD_FILTERS.as_slice()),
        ("LINUX_SHARD_FILTERS", LINUX_SHARD_FILTERS.as_slice()),
    ] {
        assert!(
            lists.iter().all(|list| !list.is_empty()),
            "`{table}` holds an empty filter list, so that shard has no filter and runs every \
             test no earlier shard ran, the last shard's tests among them"
        );
        let filters: Vec<&str> = lists.iter().flat_map(|list| list.iter().copied()).collect();
        let malformed: Vec<&str> = filters
            .iter()
            .copied()
            .filter(|filter| {
                filter.is_empty() || filter.contains(char::is_whitespace) || filter.starts_with('-')
            })
            .collect();
        assert!(
            malformed.is_empty(),
            "`{table}` holds {malformed:?}. Each filter is one word of a libtest command line: \
             an empty one is no word at all, so its own shard has no filter and a later shard's \
             `--skip` takes the next word as its string; one with whitespace in it is two words; \
             and one that starts with `-` is read as an option."
        );
        let distinct: BTreeSet<&str> = filters.iter().copied().collect();
        assert_eq!(
            distinct.len(),
            filters.len(),
            "`{table}` names a filter twice, so a later shard skips one of its own filters and \
             loses the tests it selects, or one shard names a filter twice"
        );
    }

    assert_eq!(
        WINDOWS_SHARD_FLOORS.len(),
        windows.len(),
        "`WINDOWS_SHARD_FLOORS` does not hold one floor for each Windows shard"
    );
    assert!(
        WINDOWS_SHARD_FLOORS.iter().all(|floor| *floor > 0),
        "a floor in {WINDOWS_SHARD_FLOORS:?} is zero, which a shard that executed nothing clears"
    );
    assert_eq!(
        WINDOWS_SHARD_FLOORS.iter().sum::<u32>(),
        WINDOWS_TEST_FLOOR,
        "the Windows shards' floors {WINDOWS_SHARD_FLOORS:?} do not sum to {WINDOWS_TEST_FLOOR}, \
         the floor the whole suite was held to as one job: the legs together must not accept \
         fewer passing tests"
    );
}

pub(super) fn the_msrv_leg_checks_the_floor_the_manifest_publishes_on_every_platform() {
    assert_eq!(three_component("1.85"), "1.85.0");
    assert_eq!(three_component("1.85.0"), "1.85.0");
    assert_eq!(
        three_component("nightly"),
        "nightly",
        "a manifest value this does not understand must reach the equality below unchanged \
         and fail there with both strings quoted, not be normalised into agreement"
    );

    let doc = parse_workflow(&ci_workflow_text()).expect(CI_WORKFLOW);
    let complaints = ci_msrv_job_complaints(&doc);
    assert!(
        complaints.is_empty(),
        "the `{MSRV_JOB}` job does not check the floor the way the documents publish it:\n{}",
        complaints.join("\n")
    );

    let installed: Vec<&str> = field(&doc, "jobs")
        .and_then(|jobs| field(jobs, MSRV_JOB))
        .map(steps_of)
        .unwrap_or_default()
        .iter()
        .filter_map(|step| field(step, "with").and_then(|with| scalar(with, "toolchain")))
        .collect();
    let expected = declared_msrv_toolchain();
    assert_eq!(
        installed,
        vec![expected.as_str()],
        "`Cargo.toml` publishes `rust-version = \"{}\"`, whose toolchain name is \
         `{expected}`; the `{MSRV_JOB}` leg installs {installed:?}",
        declared_rust_version()
    );

    let steps = field(&doc, "jobs")
        .and_then(|jobs| field(jobs, MSRV_JOB))
        .map(steps_of)
        .unwrap_or_default();
    let install_at = steps.iter().position(|step| {
        scalar(step, "uses").is_some_and(|uses| uses.starts_with("dtolnay/rust-toolchain@"))
            && field(step, "with").and_then(|with| scalar(with, "toolchain"))
                == Some(expected.as_str())
    });
    let check_at = steps
        .iter()
        .position(|step| scalar(step, "run") == Some(MSRV_COMMAND));
    assert!(
        matches!((install_at, check_at), (Some(install), Some(check)) if install < check),
        "the `{MSRV_JOB}` leg installs toolchain `{expected}` at step {install_at:?} and runs \
         `{MSRV_COMMAND}` at step {check_at:?}. The install has to come first: it selects the \
         toolchain for the steps that follow it, and a check above it compiles on whatever \
         the runner image shipped."
    );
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

pub(super) fn the_cfg_census_evaluates_effective_predicates_against_the_valuations_ci_sets() {
    for (text, expected, why) in CFG_ESCAPES {
        let pred = parse_cfg(text, false).unwrap_or_else(|error| {
            panic!("the census cannot read `cfg({text})`, which it must: {error}")
        });
        assert_eq!(
            pred.render(),
            text,
            "`cfg({text})` did not round-trip through the parser"
        );
        let expected: BTreeSet<&str> = expected.iter().copied().collect();
        let compiled = compiled_by(&pred)
            .unwrap_or_else(|error| panic!("`cfg({text})` is undecidable: {error}"));
        assert_eq!(compiled, expected, "`cfg({text})` -- {why}");
    }

    let unmodelled = parse_cfg("feature = \"unshipped\"", false).expect("a parseable predicate");
    let refused = compiled_by(&unmodelled);
    assert!(
        refused.is_err(),
        "a cfg key no valuation models was decided anyway, as {refused:?}"
    );

    let mut domain = scanned_sources();
    let real = domain.len();
    let fixture = "fixtures/cfg-census-control.rs";
    domain.push((fixture.to_owned(), CFG_CENSUS_CONTROL.to_owned()));
    let (sites, unreadable) = cfg_regions(&domain);
    assert!(
        unreadable.is_empty(),
        "the census could not read {} occurrence(s):\n{}",
        unreadable.len(),
        unreadable.join("\n")
    );
    let gates: Vec<&CfgSite> = sites
        .iter()
        .filter(|site| site.form == CfgForm::Gate)
        .collect();
    assert!(
        real > 30 && gates.len() > CFG_GATE_FLOOR,
        "the control was scanned inside a truncated domain: {real} files, {} gates",
        gates.len()
    );

    let injected: Vec<&CfgSite> = sites.iter().filter(|site| site.path == fixture).collect();
    let rendered: Vec<&str> = injected
        .iter()
        .filter(|site| site.form == CfgForm::Gate)
        .map(|site| site.rendered.as_str())
        .collect();
    assert_eq!(
        rendered, CONTROL_GATES,
        "the control fixture produced the wrong gates. `haiku` or `plan9` among them is a \
         non-gating form counted as a gate; a missing `all(...)` is a stacked attribute or a \
         module guard the scan did not conjoin; `android` is a `let` binding read as a \
         predicate, and a `cfg(` from `fn cfg(bits: u32)` is a parameter list read as one."
    );

    let by_form: BTreeMap<CfgForm, Vec<&str>> =
        injected
            .iter()
            .fold(BTreeMap::new(), |mut acc: BTreeMap<_, Vec<&str>>, site| {
                acc.entry(site.form)
                    .or_default()
                    .push(site.written.as_str());
                acc
            });
    assert_eq!(
        by_form.get(&CfgForm::Attribute).map(Vec::as_slice),
        Some(["target_os = \"haiku\""].as_slice()),
        "`#[cfg_attr(P, attr)]` applies an attribute conditionally; the item is compiled \
         everywhere and it is not a platform demand"
    );
    assert_eq!(
        by_form.get(&CfgForm::Macro).map(Vec::as_slice),
        Some(["target_os = \"plan9\""].as_slice()),
        "`cfg!(P)` is an expression: both arms around it compile on every platform"
    );

    let stacked = injected
        .iter()
        .find(|site| site.rendered == "all(unix, target_os = \"macos\")")
        .expect("the stacked control");
    assert_eq!(
        stacked.written, "all(unix, target_os = \"macos\")",
        "stacked `#[cfg]`s are one item's predicate, not two items'"
    );
    let nested = injected
        .iter()
        .find(|site| site.rendered == "all(windows, test)")
        .expect("the nested control");
    assert_eq!(
        nested.written, "test",
        "the nested item writes only `test`; `windows` comes from the module around it"
    );
    assert_eq!(
        compiled_by(&nested.pred).expect("decidable"),
        BTreeSet::from(["windows-latest"]),
        "an item inside a `#[cfg(windows)] mod` is not compiled by the Linux leg, whatever \
         its own attribute says"
    );
}

pub(super) fn every_platform_this_crate_configures_for_has_a_clippy_gate_the_aggregate_requires() {
    let sources = scanned_sources();
    let (sites, unreadable) = cfg_regions(&sources);
    assert!(
        unreadable.is_empty(),
        "the census could not read {} occurrence(s):\n{}",
        unreadable.len(),
        unreadable.join("\n")
    );
    let gates: Vec<&CfgSite> = sites
        .iter()
        .filter(|site| site.form == CfgForm::Gate)
        .collect();
    assert!(
        gates.len() > CFG_GATE_FLOOR,
        "only {} gating cfg attribute(s) found across {} files; the census is reading the \
         wrong shape",
        gates.len(),
        sources.len()
    );
    assert!(
        gates
            .iter()
            .any(|site| site.written == "not(any(target_os = \"linux\", target_os = \"macos\"))"),
        "the census did not find the nested negated predicate this tree is known to carry, \
         so it is reading a narrower grammar than the tree uses"
    );
    let under_a_file_guard: BTreeSet<&str> = gates
        .iter()
        .filter(|site| site.rendered.starts_with("all(test,") || site.rendered == "test")
        .map(|site| site.path.as_str())
        .collect();
    assert!(
        under_a_file_guard.len() >= WHOLE_FILE_TEST_MODULES.len(),
        "only {} file(s) carry a `test` guard the census resolved, and \
         `the_whole_file_test_modules_are_resolved_from_the_declarations_not_the_file_names` \
         resolves {} whole-file test modules on its own",
        under_a_file_guard.len(),
        WHOLE_FILE_TEST_MODULES.len()
    );

    let mut uncovered: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for site in &gates {
        let compiled = compiled_by(&site.pred).unwrap_or_else(|error| {
            panic!(
                "{}:{}: `cfg({})` cannot be decided: {error}",
                site.path, site.line, site.rendered
            )
        });
        if compiled.is_empty() {
            uncovered
                .entry(site.rendered.as_str())
                .or_default()
                .push(format!("{}:{}", site.path, site.line));
        }
    }
    let acknowledged: BTreeSet<&str> = NO_CI_RUNNER_COMPILES
        .iter()
        .map(|(pred, _)| *pred)
        .collect();
    let found: BTreeSet<&str> = uncovered.keys().copied().collect();
    assert_eq!(
        found, acknowledged,
        "the set of effective predicates no CI runner compiles moved. Every such body is \
         outside the effect denylist's reach on every job CI runs: add the platform's Clippy \
         leg, or add a row to `NO_CI_RUNNER_COMPILES` saying why the body is unreachable on \
         purpose.\n{uncovered:#?}"
    );

    for target in &CI_TARGETS {
        let only = BTreeSet::from([target.runner]);
        let witness = gates
            .iter()
            .find(|site| compiled_by(&site.pred).is_ok_and(|compiled| compiled == only));
        assert!(
            witness.is_some(),
            "no body in this tree is compiled by `{}` alone, so nothing here establishes \
             that its Clippy leg is needed",
            target.runner
        );
        let compiles_the_tuple = match cross_target(target.clippy_gate) {
            Some(triple) => triple == target.triple,
            None => target.check_runner == target.runner,
        };
        assert!(
            compiles_the_tuple,
            "the `{}` gate, `{}` on `{}`, does not compile `{}`. The census credits it with \
             every region that tuple compiles, so it has to compile them: natively on `{}`, or \
             by naming the tuple with `--target`.",
            target.triple, target.clippy_gate, target.check_runner, target.triple, target.runner
        );
    }

    let doc = parse_workflow(&ci_workflow_text()).expect(CI_WORKFLOW);
    let complaints = workflow_complaints(&doc);
    assert!(
        complaints.is_empty(),
        "{CI_WORKFLOW} does not wire the gates its own cfg census requires:\n{}",
        complaints.join("\n\n")
    );
}
