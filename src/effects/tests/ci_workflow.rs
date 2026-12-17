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
    BUILD_ARCHIVE_WINDOWS, BUILD_JOBS, BUILD_TESTS_WINDOWS_JOB, CI_TARGETS, CI_WORKFLOW,
    GOLDEN_IMAGE_TOOLCHAIN, MSRV_COMMAND, MSRV_JOB, OVERRIDING_REPO_FILES, RUSTFLAGS_KEY,
    TEMP_FOLDS_CASE_KEY, TEST_JOBS, TEST_WINDOWS_HOSTED_JOB, WINDOWS_SHARD_COUNT,
    WINDOWS_SHARD_FLOOR, WINDOWS_SHARD_WITNESS, WINDOWS_TEST_FLOOR,
};
use super::workflow::{
    WORKFLOW_ESCAPES, ci_build_tests_job_complaints, ci_msrv_job_complaints,
    ci_test_job_complaints, ci_test_windows_hosted_job_complaints,
    ci_windows_build_witness_complaints, ci_workflow_text, complaint_codes, cross_target,
    declared_msrv_toolchain, declared_rust_version, field, field_names, mutate_workflow,
    parse_workflow, partition_specs, rustflags_complaints, scalar, steps_of, three_component,
    workflow_complaints,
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
    let build_complaints = ci_build_tests_job_complaints(&doc);
    assert!(
        build_complaints.is_empty(),
        "the build-tests jobs do not satisfy the contract:\n{}",
        build_complaints.join("\n")
    );
    let complaints = ci_test_job_complaints(&doc);
    assert!(
        complaints.is_empty(),
        "the test jobs do not run these fixtures the way they need:\n{}",
        complaints.join("\n")
    );
    let builds: Vec<(&str, &str)> = BUILD_JOBS.iter().map(|row| (row.id, row.runner)).collect();
    assert_eq!(
        builds,
        [
            ("build-tests-linux", "ubuntu-latest"),
            ("build-tests-macos", "macos-latest"),
            ("build-tests-windows", "windows-latest"),
        ],
        "the build-tests jobs are not one job per platform in order"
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
            "`{}`'s pinned step map does not match its platform's case-fold declaration",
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
    let manifest_raw = fs::read_to_string(root.join("Cargo.toml")).expect("Cargo.toml");
    let manifest: toml::Value = toml::from_str(&manifest_raw).expect("Cargo.toml parses");
    assert!(
        manifest.get("workspace").is_none(),
        "Cargo.toml declares a workspace, so `--all-targets --all-features` no longer selects \
         this crate: `default-members` decides, and a member with no tests makes every CI \
         command succeed without running this suite."
    );
    let custom_harnesses = custom_harness_complaints(&manifest);
    assert!(
        custom_harnesses.is_empty(),
        "Cargo.toml declares target(s) with `harness = false`: {custom_harnesses:?}. \
         `cargo-nextest` drives every archived test binary through libtest's `--list --format \
         terse` / `--exact --nocapture` protocol, so a custom harness target either fails \
         listing across all three OSes or silently lists zero tests (closing \
         `PR405-CUSTOM-HARNESS-GETS-LIBTEST-FLAGS`)."
    );
    for (label, extra) in [
        ("lib", "\n[lib]\nharness = false\n"),
        ("test", "\n[[test]]\nname = \"custom\"\nharness = false\n"),
        ("bench", "\n[[bench]]\nname = \"custom\"\nharness = false\n"),
    ] {
        let mutated: toml::Value =
            toml::from_str(&format!("{manifest_raw}{extra}")).expect("mutated Cargo.toml parses");
        let refused = custom_harness_complaints(&mutated);
        assert!(
            !refused.is_empty(),
            "adding `{label}` with `harness = false` to Cargo.toml was not refused"
        );
    }
    let nextest_cfg = fs::read_to_string(root.join(".config/nextest.toml"))
        .expect(".config/nextest.toml must exist so build-once archives include debug/deps");
    let nextest_complaints = nextest_config_complaints(&nextest_cfg);
    assert!(
        nextest_complaints.is_empty(),
        ".config/nextest.toml drifted from the CI-pinned configuration:\n{}",
        nextest_complaints.join("\n")
    );
    // Mutation witnesses for `PR543-NEXTEST-CONFIG-UNPINNED`: any key added to `[profile.ci]`
    // (such as `retries` or `default-filter`) or any changed key anywhere in `.config/nextest.toml`
    // must be refused.
    for (label, extra) in [
        ("retries", "\nretries = 3\n"),
        ("default-filter", "\ndefault-filter = 'not test(recover)'\n"),
    ] {
        let mutated = format!("{nextest_cfg}{extra}");
        let refused = nextest_config_complaints(&mutated);
        assert!(
            !refused.is_empty(),
            "adding `{label}` to `.config/nextest.toml` was not refused"
        );
    }
}

fn custom_harness_complaints(manifest: &toml::Value) -> Vec<String> {
    let mut complaints = Vec::new();
    if let Some(lib) = manifest.get("lib") {
        if let Some(harness) = lib.get("harness") {
            if harness.as_bool() != Some(true) {
                complaints.push(format!("[lib] harness = {harness}"));
            }
        }
    }
    for section in ["bin", "test", "example", "bench"] {
        if let Some(entries) = manifest.get(section).and_then(toml::Value::as_array) {
            for (index, entry) in entries.iter().enumerate() {
                if let Some(harness) = entry.get("harness") {
                    if harness.as_bool() != Some(true) {
                        let name = entry
                            .get("name")
                            .and_then(toml::Value::as_str)
                            .unwrap_or("<unnamed>");
                        complaints.push(format!(
                            "[[{section}]] #{index} ({name}) harness = {harness}"
                        ));
                    }
                }
            }
        }
    }
    complaints
}

fn nextest_config_complaints(raw: &str) -> Vec<String> {
    const PINNED_NEXTEST_TOML: &str = r#"[profile.default]
archive.include = [
    { path = "debug/deps", relative-to = "target", depth = 1, on-missing = "ignore" },
    { path = "debug/build", relative-to = "target", depth = "infinite", on-missing = "ignore" },
]

[profile.ci]
fail-fast = false
status-level = "pass"
final-status-level = "slow"
slow-timeout = { period = "60s", terminate-after = 10 }
leak-timeout = "5s"
"#;
    let parsed: toml::Value = match toml::from_str(raw) {
        Ok(value) => value,
        Err(error) => return vec![format!(".config/nextest.toml failed to parse: {error}")],
    };
    let expected: toml::Value =
        toml::from_str(PINNED_NEXTEST_TOML).expect("pinned nextest config parses");
    if parsed != expected {
        return vec![format!(
            ".config/nextest.toml parsed as:\n{parsed:#?}\n\nexpected exact pinned config:\n\
             {expected:#?}\n\nEvery key in `.config/nextest.toml` governs `--profile ci` across \
             all 28 test shards (retries, filters, archive contents, timeouts), so any addition \
             or edit must update this contract in the same pull request."
        )];
    }
    Vec::new()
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

pub(super) fn the_hosted_windows_shards_run_the_suite_on_the_compiler_they_install() {
    let doc = parse_workflow(&ci_workflow_text()).expect(CI_WORKFLOW);
    let build_complaints = ci_build_tests_job_complaints(&doc);
    assert!(
        build_complaints.is_empty(),
        "the Windows build-tests job does not match the contract:\n{}",
        build_complaints.join("\n")
    );
    let complaints = ci_test_windows_hosted_job_complaints(&doc);
    assert!(
        complaints.is_empty(),
        "the Windows suite's hosted shards do not match the contract:\n{}",
        complaints.join("\n")
    );
    for job_id in [BUILD_TESTS_WINDOWS_JOB, TEST_WINDOWS_HOSTED_JOB] {
        let installed: Vec<&str> = field(&doc, "jobs")
            .and_then(|jobs| field(jobs, job_id))
            .map(steps_of)
            .unwrap_or_default()
            .iter()
            .filter_map(|step| field(step, "with").and_then(|with| scalar(with, "toolchain")))
            .collect();
        assert_eq!(
            installed,
            [GOLDEN_IMAGE_TOOLCHAIN],
            "`{job_id}` installs {installed:?}, not `{GOLDEN_IMAGE_TOOLCHAIN}`"
        );
    }
}

pub(super) fn the_shard_tables_run_every_test_in_exactly_one_shard() {
    for (platform, shards) in [
        ("Linux", TEST_JOBS[0].shards),
        ("macOS", TEST_JOBS[1].shards),
        ("Windows", WINDOWS_SHARD_COUNT),
    ] {
        let specs = partition_specs(shards);
        assert_eq!(
            specs.len(),
            shards,
            "{platform} partition spec count mismatch"
        );
        let distinct: BTreeSet<&str> = specs.iter().map(String::as_str).collect();
        assert_eq!(
            distinct.len(),
            shards,
            "{platform} partition specs contain duplicates: {specs:?}"
        );
        for (index, spec) in specs.iter().enumerate() {
            assert_eq!(
                spec,
                &format!("{}/{shards}", index + 1),
                "{platform} partition {index} is `{spec}`, not `{}/{shards}`",
                index + 1
            );
        }
    }
    const {
        assert!(
            WINDOWS_SHARD_FLOOR > 0,
            "WINDOWS_SHARD_FLOOR must be positive"
        );
    }
    let total_floor = u32::try_from(WINDOWS_SHARD_COUNT)
        .expect("shard count fits u32")
        .checked_mul(WINDOWS_SHARD_FLOOR)
        .expect("floor product fits u32");
    assert!(
        total_floor >= WINDOWS_TEST_FLOOR,
        "Windows shard floors ({WINDOWS_SHARD_COUNT} * {WINDOWS_SHARD_FLOOR} = {total_floor}) \
         are below the suite floor of {WINDOWS_TEST_FLOOR}"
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
    let written_gates = gates.iter().filter(|site| !site.written.is_empty()).count();
    assert!(
        real > 30 && written_gates > CFG_GATE_FLOOR,
        "the control was scanned inside a truncated domain: {real} files, {written_gates} written gates"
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
    let written_gates = gates.iter().filter(|site| !site.written.is_empty()).count();
    assert!(
        written_gates > CFG_GATE_FLOOR,
        "only {written_gates} gating cfg attribute(s) found across {} files; the census is \
         reading the wrong shape",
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
        .filter(|site| site.pred.entails_test())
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
    let file_guarded_test_modules: BTreeSet<&str> = gates
        .iter()
        .filter(|site| site.written.is_empty() && site.pred.entails_test())
        .map(|site| site.path.as_str())
        .collect();
    let missing_whole_file_test_modules: Vec<String> = WHOLE_FILE_TEST_MODULES
        .iter()
        .map(|rel| format!("src/{}", rel.to_string_lossy().replace('\\', "/")))
        .filter(|path| !file_guarded_test_modules.contains(path.as_str()))
        .collect();
    assert!(
        missing_whole_file_test_modules.is_empty(),
        "whole-file test module(s) in `WHOLE_FILE_TEST_MODULES` received no inherited \
         file-level `test` guard from `cfg_regions`: {missing_whole_file_test_modules:#?}"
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

pub(super) fn cfg_regions_propagates_inherited_guards_through_unattributed_child_modules() {
    let mut sources: Vec<(String, String)> = vec![
        (
            "fixtures/pkg/mod.rs".to_owned(),
            concat!(
                "#[cfg(test)]\n",
                "mod tests;\n",
                "#[cfg(test)]\n",
                "pub(crate) mod test_support {\n",
                "    pub(crate) mod readiness;\n",
                "}\n",
                "fn decoys() {\n",
                "    // mod ghost_in_comment;\n",
                "    let _ = \"mod ghost_in_string;\";\n",
                "    let r#mod = 1;\n",
                "    let _ = r#mod;\n",
                "    let _ = stringify!(mod ghost_in_parens;);\n",
                "}\n",
            )
            .to_owned(),
        ),
        (
            "fixtures/pkg/tests.rs".to_owned(),
            concat!(
                "mod unix_helper;\n",
                "pub mod plain_child;\n",
                "pub(super) mod nested_parent;\n",
                "mod inner_cfg_child;\n",
                "#[cfg(test)]\n",
                "mod explicit_child;\n",
                "pub(crate) mod inline_holder {\n",
                "    pub(in super) mod inline_child;\n",
                "}\n",
                "mod split_01;\n",
                "mod split_02;\n",
                "mod split_03;\n",
                "mod split_04;\n",
                "mod split_05;\n",
                "mod split_06;\n",
                "mod split_07;\n",
                "mod split_08;\n",
                "mod split_09;\n",
                "mod split_10;\n",
                "mod split_11;\n",
                "mod split_12;\n",
            )
            .to_owned(),
        ),
        (
            "fixtures/pkg/tests/unix_helper.rs".to_owned(),
            "#[cfg(unix)]\nfn posix_only() {}\n".to_owned(),
        ),
        (
            "fixtures/pkg/tests/plain_child.rs".to_owned(),
            "pub fn no_inner_cfg_at_all() {}\n".to_owned(),
        ),
        (
            "fixtures/pkg/tests/nested_parent.rs".to_owned(),
            "mod leaf;\n".to_owned(),
        ),
        (
            "fixtures/pkg/tests/nested_parent/leaf.rs".to_owned(),
            "fn two_unattributed_hops_down() {}\n".to_owned(),
        ),
        (
            "fixtures/pkg/tests/inner_cfg_child.rs".to_owned(),
            "#![cfg(unix)]\nmod inner_cfg_leaf;\n".to_owned(),
        ),
        (
            "fixtures/pkg/tests/inner_cfg_child/inner_cfg_leaf.rs".to_owned(),
            "fn leaf_under_inner_cfg() {}\n".to_owned(),
        ),
        (
            "fixtures/pkg/tests/explicit_child.rs".to_owned(),
            "#[cfg(unix)]\nfn redundant_test_parent() {}\n".to_owned(),
        ),
        (
            "fixtures/pkg/tests/inline_holder/inline_child.rs".to_owned(),
            "fn under_unattributed_inline_module() {}\n".to_owned(),
        ),
        (
            "fixtures/pkg/test_support/readiness.rs".to_owned(),
            "#[cfg(unix)]\nfn readiness_unix() {}\n".to_owned(),
        ),
    ];
    for index in 1..=12 {
        sources.push((
            format!("fixtures/pkg/tests/split_{index:02}.rs"),
            format!("fn test_case_{index:02}() {{}}\n"),
        ));
    }

    let (sites, unreadable) = cfg_regions(&sources);
    assert!(
        unreadable.is_empty(),
        "unexpected unreadable errors: {unreadable:#?}"
    );
    let gates: Vec<&CfgSite> = sites
        .iter()
        .filter(|site| site.form == CfgForm::Gate)
        .collect();

    // Unattributed child inherits `test` and conjoins it onto inner `#[cfg(unix)]`.
    let unix_helper_inner = gates
        .iter()
        .find(|site| site.path == "fixtures/pkg/tests/unix_helper.rs" && site.written == "unix")
        .expect("unix_helper inner #[cfg(unix)] site");
    assert_eq!(
        unix_helper_inner.rendered, "all(test, unix)",
        "unattributed child under #[cfg(test)] parent must inherit `test`"
    );

    // Redundant `#[cfg(test)]` child of `#[cfg(test)]` parent flattens `all(test, test)` to `test`.
    let explicit_inner = gates
        .iter()
        .find(|site| site.path == "fixtures/pkg/tests/explicit_child.rs" && site.written == "unix")
        .expect("explicit_child inner #[cfg(unix)] site");
    assert_eq!(
        explicit_inner.rendered, "all(test, unix)",
        "redundant #[cfg(test)] declarations must flatten rather than nest `all(all(test, test), unix)`"
    );

    // Unattributed external child inside an inline `#[cfg(test)]` module inherits `test`.
    let readiness_inner = gates
        .iter()
        .find(|site| {
            site.path == "fixtures/pkg/test_support/readiness.rs" && site.written == "unix"
        })
        .expect("readiness inner #[cfg(unix)] site");
    assert_eq!(readiness_inner.rendered, "all(test, unix)");

    // Inner `#![cfg(unix)]` emits a gate site conjoined with the inherited file guard
    // and propagates `all(test, unix)` to its own unattributed child module.
    let inner_cfg_site = gates
        .iter()
        .find(|site| site.path == "fixtures/pkg/tests/inner_cfg_child.rs" && site.written == "unix")
        .expect("inner_cfg_child #![cfg(unix)] site");
    assert_eq!(inner_cfg_site.line, 1);
    assert_eq!(inner_cfg_site.rendered, "all(test, unix)");
    let inner_cfg_leaf_site = gates
        .iter()
        .find(|site| {
            site.path == "fixtures/pkg/tests/inner_cfg_child/inner_cfg_leaf.rs"
                && site.written.is_empty()
        })
        .expect("inner_cfg_leaf file-level gate");
    assert_eq!(inner_cfg_leaf_site.rendered, "all(test, unix)");

    // Every child — including files with ZERO inner `#[cfg(...)]` attributes,
    // multi-hop unattributed children, inline-module children, and all 12 split
    // submodules — gets a file-level `test` gate and enters `under_a_file_guard`.
    let under_a_file_guard: BTreeSet<&str> = gates
        .iter()
        .filter(|site| site.pred.entails_test())
        .map(|site| site.path.as_str())
        .collect();
    let file_guarded: BTreeSet<&str> = gates
        .iter()
        .filter(|site| site.written.is_empty() && site.pred.entails_test())
        .map(|site| site.path.as_str())
        .collect();
    let mut expected_guarded = vec![
        "fixtures/pkg/tests.rs".to_owned(),
        "fixtures/pkg/tests/unix_helper.rs".to_owned(),
        "fixtures/pkg/tests/plain_child.rs".to_owned(),
        "fixtures/pkg/tests/nested_parent.rs".to_owned(),
        "fixtures/pkg/tests/nested_parent/leaf.rs".to_owned(),
        "fixtures/pkg/tests/inner_cfg_child.rs".to_owned(),
        "fixtures/pkg/tests/inner_cfg_child/inner_cfg_leaf.rs".to_owned(),
        "fixtures/pkg/tests/explicit_child.rs".to_owned(),
        "fixtures/pkg/tests/inline_holder/inline_child.rs".to_owned(),
        "fixtures/pkg/test_support/readiness.rs".to_owned(),
    ];
    for index in 1..=12 {
        expected_guarded.push(format!("fixtures/pkg/tests/split_{index:02}.rs"));
    }
    for path in &expected_guarded {
        assert!(
            under_a_file_guard.contains(path.as_str()),
            "`{path}` missing from `under_a_file_guard`"
        );
        assert!(
            file_guarded.contains(path.as_str()),
            "`{path}` missing file-level `test` guard"
        );
    }
    assert!(
        !file_guarded.contains("fixtures/pkg/mod.rs"),
        "parent module is not test-only and must not receive a file-level `test` guard"
    );

    // Measure the live tree baseline before simulating PR #622 and unattributed child
    // splits under `src/engine/tests.rs` so delta assertions cannot pass by slack.
    let base_sources = scanned_sources();
    let (base_sites, base_unreadable) = cfg_regions(&base_sources);
    assert!(
        base_unreadable.is_empty(),
        "unmodified live tree produced unreadable errors: {base_unreadable:#?}"
    );
    let base_file_guarded: BTreeSet<&str> = base_sites
        .iter()
        .filter(|site| {
            site.form == CfgForm::Gate && site.written.is_empty() && site.pred.entails_test()
        })
        .map(|site| site.path.as_str())
        .collect();

    // Live-tree regression matching PR #622's exact shape: 12 `#[cfg(test)] mod ...;`
    // submodules declared in `src/engine/tests.rs` (8 carrying an inner `#[cfg(unix)]`
    // and 4 carrying zero inner `#[cfg(...)]` attributes), plus 2 unattributed `mod ...;`
    // submodules (1 with inner `#[cfg(unix)]`, 1 with zero inner `#[cfg(...)]`).
    let mut live_augmented = base_sources.clone();
    let (_, engine_tests) = live_augmented
        .iter_mut()
        .find(|(path, _)| path == "src/engine/tests.rs")
        .expect("src/engine/tests.rs is in the scanned domain");
    let mut pr622_with_inner = Vec::with_capacity(8);
    let mut pr622_without_inner = Vec::with_capacity(4);
    for index in 1..=12 {
        let name = format!("sim_pr622_sub_{index:02}");
        engine_tests.push_str(&format!("\n#[cfg(test)]\nmod {name};\n"));
        let path = format!("src/engine/tests/{name}.rs");
        if index <= 8 {
            pr622_with_inner.push(path);
        } else {
            pr622_without_inner.push(path);
        }
    }
    let unattr_with_inner = "src/engine/tests/sim_unattributed_unix.rs".to_owned();
    let unattr_plain = "src/engine/tests/sim_unattributed_plain.rs".to_owned();
    engine_tests.push_str("\nmod sim_unattributed_unix;\nmod sim_unattributed_plain;\n");
    for path in &pr622_with_inner {
        live_augmented.push((
            path.clone(),
            "#[cfg(unix)]\nfn simulated_unix_test() {}\n".to_owned(),
        ));
    }
    for path in &pr622_without_inner {
        live_augmented.push((path.clone(), "fn simulated_plain_test() {}\n".to_owned()));
    }
    live_augmented.push((
        unattr_with_inner.clone(),
        "#[cfg(unix)]\nfn simulated_unattr_unix_test() {}\n".to_owned(),
    ));
    live_augmented.push((
        unattr_plain.clone(),
        "fn simulated_unattr_plain_test() {}\n".to_owned(),
    ));

    let (live_sites, live_unreadable) = cfg_regions(&live_augmented);
    assert!(
        live_unreadable.is_empty(),
        "live tree plus simulated engine/tests submodules produced unreadable errors: \
         {live_unreadable:#?}"
    );
    let live_gates: Vec<&CfgSite> = live_sites
        .iter()
        .filter(|site| site.form == CfgForm::Gate)
        .collect();
    let live_file_guarded: BTreeSet<&str> = live_gates
        .iter()
        .filter(|site| site.written.is_empty() && site.pred.entails_test())
        .map(|site| site.path.as_str())
        .collect();
    assert_eq!(
        live_file_guarded.len(),
        base_file_guarded.len() + 14,
        "every simulated submodule (12 PR #622-shaped + 2 unattributed) must add an exact \
         file-level `test` guard"
    );
    for path in pr622_with_inner
        .iter()
        .chain(std::iter::once(&unattr_with_inner))
    {
        assert!(
            live_file_guarded.contains(path.as_str()),
            "simulated submodule `{path}` missed file-level `test` guard"
        );
        let inner = live_gates
            .iter()
            .find(|site| site.path == *path && site.written == "unix")
            .unwrap_or_else(|| panic!("expected inner `#[cfg(unix)]` site in `{path}`"));
        assert_eq!(
            inner.rendered, "all(test, unix)",
            "`{path}` must flatten/inherit `test` onto inner `#[cfg(unix)]` rather than nesting \
             `all(all(test, test), unix)` or dropping `test`"
        );
    }
    for path in pr622_without_inner
        .iter()
        .chain(std::iter::once(&unattr_plain))
    {
        let file_sites: Vec<&&CfgSite> = live_gates
            .iter()
            .filter(|site| site.path == *path)
            .collect();
        assert_eq!(
            file_sites.len(),
            1,
            "zero-inner-cfg submodule `{path}` should carry only its synthesized file-level gate"
        );
        assert_eq!(file_sites[0].line, 1);
        assert_eq!(file_sites[0].written, "");
        assert_eq!(file_sites[0].rendered, "test");
    }
}

pub(super) fn cfg_regions_catches_uncompilable_platform_conflicts_through_unattributed_children() {
    let sources = vec![
        (
            "fixtures/plat/mod.rs".to_owned(),
            concat!(
                "#[cfg(unix)]\n",
                "mod posix;\n",
                "#[cfg(unix)]\n",
                "mod cleanup {\n",
                "    mod scopes;\n",
                "}\n",
            )
            .to_owned(),
        ),
        (
            "fixtures/plat/posix.rs".to_owned(),
            "mod inner;\nmod inner_conflict;\n".to_owned(),
        ),
        (
            "fixtures/plat/posix/inner.rs".to_owned(),
            "#[cfg(windows)]\nfn impossible_under_unix_parent() {}\n".to_owned(),
        ),
        (
            "fixtures/plat/posix/inner_conflict.rs".to_owned(),
            "#![cfg(windows)]\nfn impossible_inner_cfg_under_unix_parent() {}\n".to_owned(),
        ),
        (
            "fixtures/plat/cleanup/scopes.rs".to_owned(),
            "#[cfg(windows)]\nfn impossible_under_unix_inline_module() {}\n".to_owned(),
        ),
    ];

    let (sites, unreadable) = cfg_regions(&sources);
    assert!(
        unreadable.is_empty(),
        "unexpected unreadable errors: {unreadable:#?}"
    );
    for path in [
        "fixtures/plat/posix/inner.rs",
        "fixtures/plat/posix/inner_conflict.rs",
        "fixtures/plat/cleanup/scopes.rs",
    ] {
        let conflict = sites
            .iter()
            .find(|site| site.path == path && site.written == "windows")
            .unwrap_or_else(|| panic!("expected `windows` gate site in `{path}`"));
        assert_eq!(
            conflict.rendered, "all(unix, windows)",
            "`{path}` must inherit `unix` from its ancestor and resolve `all(unix, windows)`"
        );
        assert!(
            compiled_by(&conflict.pred).expect("decidable").is_empty(),
            "`{path}` conflict `{}` must be detected as compiled by no CI runner",
            conflict.rendered
        );
    }

    // A guarded `mod` whose name comes from a macro metavariable cannot be resolved to a
    // file and must be reported unreadable rather than silently dropping the guard; an
    // unguarded macro matcher `(mod $n:ident)` remains readable.
    for macro_source in [
        "macro_rules! platform { ($name:ident) => { #[cfg(windows)] mod $name; }; }\n\
         platform!(winonly);\n",
        "macro_rules! platform { ($vis:vis $name:ident) => { #[cfg(windows)] $vis mod $name; }; }\n",
    ] {
        let macro_mod = vec![(
            "fixtures/macro_mod/mod.rs".to_owned(),
            macro_source.to_owned(),
        )];
        let (_, macro_unreadable) = cfg_regions(&macro_mod);
        assert!(
            macro_unreadable
                .iter()
                .any(|msg| msg.contains("guards a `mod` declaration")),
            "macro-named guarded `mod` was dropped silently for {macro_source:?}: \
             {macro_unreadable:#?}"
        );
    }
    let unguarded_matcher = vec![(
        "fixtures/macro_matcher/mod.rs".to_owned(),
        "macro_rules! m { (mod $n:ident) => {}; }\n".to_owned(),
    )];
    let (_, matcher_unreadable) = cfg_regions(&unguarded_matcher);
    assert!(
        matcher_unreadable.is_empty(),
        "unguarded macro matcher `(mod $n:ident)` must remain readable: {matcher_unreadable:#?}"
    );

    // Cyclic module declarations (including through an unattributed back-edge) must be refused.
    let cyclic = vec![
        (
            "src/lib.rs".to_owned(),
            "#[cfg(test)] mod main;\n".to_owned(),
        ),
        ("src/main.rs".to_owned(), "mod lib;\n".to_owned()),
    ];
    let (_, cyclic_unreadable) = cfg_regions(&cyclic);
    assert!(
        cyclic_unreadable.iter().any(|msg| msg.contains("cyclic")),
        "cyclic module declarations were not reported: {cyclic_unreadable:#?}"
    );

    // An unattributed `mod` whose file is absent from the scanned domain, or two
    // declarations resolving to the same file, must be reported unreadable rather than
    // silently dropped or overwritten.
    let missing = vec![(
        "fixtures/missing/mod.rs".to_owned(),
        "mod ghost;\n".to_owned(),
    )];
    let (_, missing_unreadable) = cfg_regions(&missing);
    assert!(
        missing_unreadable
            .iter()
            .any(|msg| msg.contains("mod ghost;")),
        "missing unattributed child module was not reported: {missing_unreadable:#?}"
    );
    let duplicate = vec![
        (
            "fixtures/dup/mod.rs".to_owned(),
            "#[cfg(unix)]\nmod imp;\n#[cfg(windows)]\nmod imp;\n".to_owned(),
        ),
        ("fixtures/dup/imp.rs".to_owned(), "fn f() {}\n".to_owned()),
    ];
    let (_, dup_unreadable) = cfg_regions(&duplicate);
    assert!(
        dup_unreadable
            .iter()
            .any(|msg| msg.contains("already declared")),
        "duplicate declarations targeting the same file were not reported: {dup_unreadable:#?}"
    );

    // `entails_test` matches conjunctive `test` guards regardless of operand order and
    // rejects disjunctive or negated forms like `any(unix, test)` and `not(test)`.
    for yes in [
        "test",
        "all(test, unix)",
        "all(unix, test)",
        "not(any(not(test), unix))",
    ] {
        let pred = parse_cfg(yes, false).expect("valid cfg");
        assert!(pred.entails_test(), "`{yes}` must entail `test`");
    }
    for no in ["any(unix, test)", "not(test)", "unix", "all(unix, windows)"] {
        let pred = parse_cfg(no, false).expect("valid cfg");
        assert!(!pred.entails_test(), "`{no}` must not entail `test`");
    }
}
