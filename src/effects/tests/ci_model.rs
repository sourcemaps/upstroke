#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

pub(super) const CI_WORKFLOW: &str = ".github/workflows/ci.yml";

pub(super) const CLIPPY_GATE: &str = "cargo clippy --all-targets --all-features -- -D warnings";

pub(super) const CLIPPY_GATE_MACOS_CROSS: &str =
    "cargo clippy --target aarch64-apple-darwin --all-targets --all-features -- -D warnings";

pub(super) const WINDOWS_BUILD_WITNESS: &str = "cargo build --all-targets --all-features";

pub(super) const GIT_IDENTITY_SCRIPT: &str = "git config --global user.email \"ci@upstroke.local\"\ngit config --global user.name \"upstroke CI\"\n";

pub(super) const INSTALL_NEXTEST_LINUX: &str = r#"set -euo pipefail
mkdir -p "$RUNNER_TEMP/nextest-bin"
archive="$RUNNER_TEMP/cargo-nextest.tar.gz"
curl -fsSL --retry 3 --retry-delay 2 -o "$archive" "https://github.com/nextest-rs/nextest/releases/download/cargo-nextest-0.9.154/cargo-nextest-0.9.154-x86_64-unknown-linux-gnu.tar.gz"
echo "4168dffaa1d41dd9490c7027e4f59fe654d0a139cebcc96bf418d42c7c4b0e31  $archive" | sha256sum -c -
tar -xzf "$archive" -C "$RUNNER_TEMP/nextest-bin" cargo-nextest
rm -f "$archive"
"#;

pub(super) const INSTALL_NEXTEST_MACOS: &str = r#"set -euo pipefail
mkdir -p "$RUNNER_TEMP/nextest-bin"
archive="$RUNNER_TEMP/cargo-nextest.tar.gz"
curl -fsSL --retry 3 --retry-delay 2 -o "$archive" "https://github.com/nextest-rs/nextest/releases/download/cargo-nextest-0.9.154/cargo-nextest-0.9.154-universal-apple-darwin.tar.gz"
echo "0418664e66de28e13d9e2cf8c3e0db947b2f59c6d5133c593538aef4e23f4ca8  $archive" | shasum -a 256 -c -
tar -xzf "$archive" -C "$RUNNER_TEMP/nextest-bin" cargo-nextest
rm -f "$archive"
"#;

pub(super) const INSTALL_NEXTEST_WINDOWS: &str = r#"$dir = Join-Path $env:RUNNER_TEMP 'nextest-bin'
New-Item -ItemType Directory -Force -Path $dir | Out-Null
$archive = Join-Path $env:RUNNER_TEMP 'cargo-nextest.zip'
curl.exe -fsSL --retry 3 --retry-delay 2 -o $archive 'https://github.com/nextest-rs/nextest/releases/download/cargo-nextest-0.9.154/cargo-nextest-0.9.154-x86_64-pc-windows-msvc.zip'
if ($LASTEXITCODE -ne 0) { throw "curl.exe failed to download cargo-nextest (exit $LASTEXITCODE)" }
$hash = (Get-FileHash -Algorithm SHA256 -Path $archive).Hash.ToLowerInvariant()
if ($hash -cne '5e12f72b603894c6e0a2b2b8c4421e1a3009633ff6ef49be8c85be61f43a9e83') { throw "cargo-nextest archive sha256 mismatch: got $hash" }
Expand-Archive -Path $archive -DestinationPath $dir -Force
Remove-Item -Force $archive
"#;

pub(super) const RECORD_RUST_VERSION_STEP_ID: &str = "rust-version";
pub(super) const RUST_VERSION_OUTPUT_EXPR: &str = "${{ steps.rust-version.outputs.version }}";
pub(super) const RECORD_RUST_VERSION_SCRIPT: &str = r#"v="$(rustc --version | awk '{print $2}')"
case "$v" in
  [0-9]*.[0-9]*.[0-9]*) ;;
  *) echo "unexpected rustc version: $v" >&2; exit 1 ;;
esac
echo "version=$v" >> "$GITHUB_OUTPUT"
"#;

pub(super) const BUILD_ARCHIVE_LINUX: &str = "\"$RUNNER_TEMP/nextest-bin/cargo-nextest\" nextest archive --all-targets --all-features --archive-file \"$RUNNER_TEMP/upstroke-tests-linux.tar.zst\"\n";

pub(super) const BUILD_ARCHIVE_MACOS: &str = "\"$RUNNER_TEMP/nextest-bin/cargo-nextest\" nextest archive --all-targets --all-features --archive-file \"$RUNNER_TEMP/upstroke-tests-macos.tar.zst\"\n";

pub(super) const BUILD_ARCHIVE_WINDOWS: &str = r#"$rustc = ((cargo rustc -q --lib -- --version) | Out-String).Trim(); $path_rustc = ((rustc --version) | Out-String).Trim(); $cargo = ((cargo --version) | Out-String).Trim()
if ($rustc -notmatch '^rustc 1\.97\.1 ' -or $path_rustc -notmatch '^rustc 1\.97\.1 ' -or $cargo -notmatch '^cargo 1\.97\.1 ') { throw "the suite would build on '$rustc' (Cargo's compiler), '$path_rustc' (PATH's rustc) and '$cargo', not the image's 1.97.1: a compiler was chosen by something other than this workflow" }
& (Join-Path $env:RUNNER_TEMP 'nextest-bin\cargo-nextest.exe') nextest archive --all-targets --all-features --archive-file (Join-Path $env:RUNNER_TEMP 'upstroke-tests-windows.tar.zst')
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
"#;

pub(super) const RUN_SHARD_LINUX: &str = "\"$RUNNER_TEMP/nextest-bin/cargo-nextest\" nextest run --profile ci --archive-file \"$RUNNER_TEMP/upstroke-tests-linux.tar.zst\" --workspace-remap \"$GITHUB_WORKSPACE\" --partition \"count:${{ matrix.partition }}\"\n";

pub(super) const RUN_SHARD_MACOS: &str = "\"$RUNNER_TEMP/nextest-bin/cargo-nextest\" nextest run --profile ci --archive-file \"$RUNNER_TEMP/upstroke-tests-macos.tar.zst\" --workspace-remap \"$GITHUB_WORKSPACE\" --partition \"count:${{ matrix.partition }}\"\n";

pub(super) const WINDOWS_TEST_FLOOR: u32 = 1700;
pub(super) const WINDOWS_SHARD_COUNT: usize = 16;
pub(super) const WINDOWS_SHARD_FLOOR: u32 = 107;

pub(super) const WINDOWS_SHARD_WITNESS: &str = r#"$path_rustc = ((rustc --version) | Out-String).Trim(); $cargo = ((cargo --version) | Out-String).Trim()
if ($path_rustc -notmatch '^rustc 1\.97\.1 ' -or $cargo -notmatch '^cargo 1\.97\.1 ') { throw "the shard would run on '$path_rustc' (PATH's rustc) and '$cargo', not the image's 1.97.1: a compiler was chosen by something other than this workflow" }
$out = Join-Path $env:RUNNER_TEMP 'suite-stdout.log'; $err = Join-Path $env:RUNNER_TEMP 'suite-stderr.log'; $nextest = Join-Path $env:RUNNER_TEMP 'nextest-bin\cargo-nextest.exe'; $archive = Join-Path $env:RUNNER_TEMP 'upstroke-tests-windows.tar.zst'
$suite = Start-Process -FilePath $nextest -ArgumentList "nextest run --profile ci --color never --archive-file `"$archive`" --workspace-remap `"$env:GITHUB_WORKSPACE`" --partition count:${{ matrix.partition }}" -NoNewWindow -PassThru -RedirectStandardOutput $out -RedirectStandardError $err; $null = $suite.Handle; $suite.WaitForExit(); $code = $suite.ExitCode
try { $out_log = @(Get-Content $out); $err_log = @(Get-Content $err); $out_log; $err_log; $left = @(Get-CimInstance Win32_Process -Filter "Name LIKE 'upstroke%'"); foreach ($p in $left) { "left running after the suite: pid $($p.ProcessId): $($p.CommandLine)"; Stop-Process -Id $p.ProcessId -Force -ErrorAction SilentlyContinue } }
catch { if ($code -ne 0) { "reading the suite's output or listing the processes it left failed: $_" } else { throw } }
if ($code -ne 0) { exit $code }
if ($left.Count -gt 0) { throw "$($left.Count) test process(es) outlived the suite, listed above: a test leaves a process running, which would hold this step open" }
$summary = @($err_log | Select-String -Pattern 'Summary \[[^\]]+\]\s+\d+ tests? run:\s+(\d+) passed')
if ($summary.Count -ne 1) { throw "shard ${{ matrix.shard }} produced $($summary.Count) nextest summary lines, expected 1" }
$passed = [int]$summary[0].Matches[0].Groups[1].Value
if ($passed -lt ${{ matrix.floor }}) { throw "shard ${{ matrix.shard }} reported $passed passing tests, below its floor of ${{ matrix.floor }}: nextest executed too few of this shard's tests" }
"shard ${{ matrix.shard }} reported $passed passing tests; its floor is ${{ matrix.floor }}"
"#;

pub(super) const HOST_ACCEPTANCE_CAPTURE: &str = r#"set -o pipefail
log="$RUNNER_TEMP/host-acceptance-record.log"
cargo test --all-features --lib engine::tests::host_acceptance_record -- --ignored --exact --nocapture | tee "$log"
if ! grep -qx 'test engine::tests::host_acceptance_record \.\.\. ok' "$log" || ! grep -q '^test result: ok\. 1 passed; 0 failed; 0 ignored; ' "$log"; then echo "the capture did not run exactly the one host acceptance test to a pass" >&2; exit 1; fi
awk '
  $1 == "UPSTROKE-HOST-ACCEPTANCE-RECORD" { f[++m] = $0 }
  END {
    nb = split(f[1], b, " "); ne = split(f[m], e, " ")
    ok = m >= 3 && nb == 7 && ne == 7 && b[2] == "v1" && b[3] == "BEGIN" && e[2] == "v1" && e[3] == "END"
    ok = ok && b[4] " " b[5] " " b[6] " " b[7] == e[4] " " e[5] " " e[6] " " e[7] && b[5] "" == (m - 2) ""
    for (k = 2; ok && k < m; k++) ok = split(f[k], c, " ") == 5 && c[2] == "v1" && c[3] "" == b[4] "" && c[4] "" == (k - 1) "" && length(c[5]) == (k < m - 1 ? 192 : 2 * (b[6] - (b[5] - 1) * 96))
    exit !ok
  }' "$log" || { echo "the host acceptance record is missing or its framing is incomplete" >&2; exit 1; }
"#;

pub(super) const HOST_ACCEPTANCE_WINDOWS_CAPTURE: &str = r#"cargo test --all-features --lib engine::tests::host_acceptance_record -- --ignored --exact --nocapture | Tee-Object -Variable capture
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
if (-not ($capture -ccontains 'test engine::tests::host_acceptance_record ... ok') -or -not ($capture -cmatch '^test result: ok\. 1 passed; 0 failed; 0 ignored; ')) { throw "the capture did not run exactly the one host acceptance test to a pass" }
$f = @($capture | Where-Object { $_ -cmatch '^UPSTROKE-HOST-ACCEPTANCE-RECORD ' } | ForEach-Object { ,($_ -split ' ') })
$ok = $f.Count -ge 3 -and $f[0].Count -eq 7 -and $f[-1].Count -eq 7 -and $f[0][1] -ceq 'v1' -and $f[0][2] -ceq 'BEGIN' -and $f[-1][1] -ceq 'v1' -and $f[-1][2] -ceq 'END' -and ($f[0][3..6] -join ' ') -ceq ($f[-1][3..6] -join ' ') -and $f[0][4] -ceq "$($f.Count - 2)"
for ($k = 1; $ok -and $k -lt $f.Count - 1; $k++) { $ok = $f[$k].Count -eq 5 -and $f[$k][1] -ceq 'v1' -and $f[$k][2] -ceq $f[0][3] -and $f[$k][3] -ceq "$k" -and $f[$k][4].Length -eq $(if ($k -lt $f.Count - 2) { 192 } else { 2 * ([long]$f[0][5] - ([long]$f[0][4] - 1) * 96) }) }
if (-not $ok) { throw "the host acceptance record is missing or its framing is incomplete" }
"#;

pub(super) const CAPABILITY_OBSERVATION: &str = r#"set -eo pipefail
log="$RUNNER_TEMP/container-capability-record.log"
cargo test --all-features --lib runner::container::tests::container_capability_record -- --ignored --exact --nocapture | tee "$log"
if ! grep -qx 'test runner::container::tests::container_capability_record \.\.\. ok' "$log" || ! grep -q '^test result: ok\. 1 passed; 0 failed; 0 ignored; ' "$log"; then echo "the observation did not run exactly the one container capability test to a pass" >&2; exit 1; fi
awk '
  $1 == "UPSTROKE-CONTAINER-CAPABILITY-RECORD" { f[++m] = $0 }
  END {
    nb = split(f[1], b, " "); ne = split(f[m], e, " ")
    ok = m >= 3 && nb == 7 && ne == 7 && b[2] == "v1" && b[3] == "BEGIN" && e[2] == "v1" && e[3] == "END"
    ok = ok && b[4] " " b[5] " " b[6] " " b[7] == e[4] " " e[5] " " e[6] " " e[7] && b[5] "" == (m - 2) ""
    for (k = 2; ok && k < m; k++) ok = split(f[k], c, " ") == 5 && c[2] == "v1" && c[3] "" == b[4] "" && c[4] "" == (k - 1) "" && length(c[5]) == (k < m - 1 ? 192 : 2 * (b[6] - (b[5] - 1) * 96))
    exit !ok
  }' "$log" || { echo "the container capability record is missing or its framing is incomplete" >&2; exit 1; }
"#;

pub(super) const CAPABILITY_WINDOWS_OBSERVATION: &str = r#"cargo test --all-features --lib runner::container::tests::container_capability_record -- --ignored --exact --nocapture | Tee-Object -Variable capture
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
if (-not ($capture -ccontains 'test runner::container::tests::container_capability_record ... ok') -or -not ($capture -cmatch '^test result: ok\. 1 passed; 0 failed; 0 ignored; ')) { throw "the observation did not run exactly the one container capability test to a pass" }
$f = @($capture | Where-Object { $_ -cmatch '^UPSTROKE-CONTAINER-CAPABILITY-RECORD ' } | ForEach-Object { ,($_ -split ' ') })
$ok = $f.Count -ge 3 -and $f[0].Count -eq 7 -and $f[-1].Count -eq 7 -and $f[0][1] -ceq 'v1' -and $f[0][2] -ceq 'BEGIN' -and $f[-1][1] -ceq 'v1' -and $f[-1][2] -ceq 'END' -and ($f[0][3..6] -join ' ') -ceq ($f[-1][3..6] -join ' ') -and $f[0][4] -ceq "$($f.Count - 2)"
for ($k = 1; $ok -and $k -lt $f.Count - 1; $k++) { $ok = $f[$k].Count -eq 5 -and $f[$k][1] -ceq 'v1' -and $f[$k][2] -ceq $f[0][3] -and $f[$k][3] -ceq "$k" -and $f[$k][4].Length -eq $(if ($k -lt $f.Count - 2) { 192 } else { 2 * ([long]$f[0][5] - ([long]$f[0][4] - 1) * 96) }) }
if (-not $ok) { throw "the container capability record is missing or its framing is incomplete" }
"#;

pub(super) const CAPABILITY_STEP_FIELDS: [&str; 4] = ["env", "name", "run", "timeout-minutes"];

pub(super) const CAPABILITY_STEP_TIMEOUT_MINUTES: i64 = 4;

pub(super) const FMT_GATE: &str = "cargo fmt --check";
pub(super) const SHELL_GATES: [&str; 5] = [
    "bash .github/scripts/test-release-record.sh",
    "bash .github/scripts/test-pr-policy.sh",
    "bash .github/scripts/test-pr-ledger-evidence.sh",
    "bash .github/scripts/test-docs-consistency.sh",
    "bash .github/scripts/test-pr-ready-audit.sh",
];

pub(super) const GATE_SCRIPTS: [&str; 9] = [
    CLIPPY_GATE,
    CLIPPY_GATE_MACOS_CROSS,
    WINDOWS_BUILD_WITNESS,
    FMT_GATE,
    SHELL_GATES[0],
    SHELL_GATES[1],
    SHELL_GATES[2],
    SHELL_GATES[3],
    SHELL_GATES[4],
];

pub(super) const UPLOAD_ARTIFACT_ACTION: &str =
    "actions/upload-artifact@ea165f8d65b6e75b540449e92b4886f43607fa02";
pub(super) const DOWNLOAD_ARTIFACT_ACTION: &str =
    "actions/download-artifact@d3f86a106a0bac45b974a628896c90dbdf5c8093";

pub(super) const PINNED_ACTIONS: [&str; 4] = [
    "actions/checkout@11d5960a326750d5838078e36cf38b85af677262",
    "dtolnay/rust-toolchain@4360b52568e2003a75bf9bc1d59f33a8e3fc893c",
    "Swatinem/rust-cache@6323deb102c322ba6fcbdcafc7e3dddab59af2b6",
    "actions/setup-python@ece7cb06caefa5fff74198d8649806c4678c61a1",
];

pub(super) const ACTION_INPUTS: [(&str, &[&str]); 6] = [
    ("actions/checkout@", &[]),
    (
        "dtolnay/rust-toolchain@",
        &["components", "targets", "toolchain"],
    ),
    ("Swatinem/rust-cache@", &[]),
    ("actions/setup-python@", &["python-version"]),
    (
        "actions/upload-artifact@",
        &["compression-level", "name", "path", "retention-days"],
    ),
    ("actions/download-artifact@", &["name", "path"]),
];

pub(super) const TOOLCHAIN_COMPONENTS: [&str; 2] = ["clippy", "rustfmt, clippy"];

pub(super) const TOOLCHAIN_TARGETS: [&str; 2] = ["aarch64-apple-darwin", MSRV_TOOLCHAIN_TARGETS];

pub(super) const GOLDEN_IMAGE_TOOLCHAIN: &str = "1.97.1";

pub(super) const TEST_WINDOWS_PLATFORM: &str = "windows-latest";

pub(super) const BUILD_TESTS_WINDOWS_JOB: &str = "build-tests-windows";
pub(super) const TEST_WINDOWS_HOSTED_JOB: &str = "test-windows-hosted";
pub(super) const TEST_WINDOWS_HOSTED_NAME: &str = "test (windows-latest, ${{ matrix.shard }})";
pub(super) const TEST_WINDOWS_HOSTED_TIMEOUT_MINUTES: i64 = 25;
pub(super) const CACHE_ACTION: &str = "Swatinem/rust-cache@";

pub(super) const TEST_WINDOWS_HOSTED_SCRIPTS: [&str; 3] = [
    GIT_IDENTITY_SCRIPT,
    INSTALL_NEXTEST_WINDOWS,
    WINDOWS_SHARD_WITNESS,
];

pub(super) const TEST_JOB_NAME: &str = "test (${{ matrix.leg }})";
pub(super) const TEST_TIMEOUT_MINUTES: i64 = 20;

pub(super) struct BuildJob {
    pub(super) id: &'static str,
    pub(super) name: &'static str,
    pub(super) runner: &'static str,
    pub(super) toolchain: &'static str,
    pub(super) outputs_rust_version: bool,
    pub(super) timeout_minutes: i64,
    pub(super) install_nextest: &'static str,
    pub(super) build_archive: &'static str,
    pub(super) capture: &'static str,
    pub(super) observation: &'static str,
    pub(super) artifact_name: &'static str,
    pub(super) artifact_path: &'static str,
    pub(super) step_env: [(&'static str, &'static str); 1],
}

pub(super) const BUILD_JOBS: [BuildJob; 3] = [
    BuildJob {
        id: "build-tests-linux",
        name: "build-tests (ubuntu-latest)",
        runner: "ubuntu-latest",
        toolchain: STABLE_TOOLCHAIN,
        outputs_rust_version: true,
        timeout_minutes: 20,
        install_nextest: INSTALL_NEXTEST_LINUX,
        build_archive: BUILD_ARCHIVE_LINUX,
        capture: HOST_ACCEPTANCE_CAPTURE,
        observation: CAPABILITY_OBSERVATION,
        artifact_name: "upstroke-tests-linux",
        artifact_path: "${{ runner.temp }}/upstroke-tests-linux.tar.zst",
        step_env: [(TEMP_FOLDS_CASE_KEY, "")],
    },
    BuildJob {
        id: "build-tests-macos",
        name: "build-tests (macos-latest)",
        runner: "macos-latest",
        toolchain: STABLE_TOOLCHAIN,
        outputs_rust_version: true,
        timeout_minutes: 25,
        install_nextest: INSTALL_NEXTEST_MACOS,
        build_archive: BUILD_ARCHIVE_MACOS,
        capture: HOST_ACCEPTANCE_CAPTURE,
        observation: CAPABILITY_OBSERVATION,
        artifact_name: "upstroke-tests-macos",
        artifact_path: "${{ runner.temp }}/upstroke-tests-macos.tar.zst",
        step_env: [(TEMP_FOLDS_CASE_KEY, "1")],
    },
    BuildJob {
        id: BUILD_TESTS_WINDOWS_JOB,
        name: "build-tests (windows-latest)",
        runner: TEST_WINDOWS_PLATFORM,
        toolchain: GOLDEN_IMAGE_TOOLCHAIN,
        outputs_rust_version: false,
        timeout_minutes: 25,
        install_nextest: INSTALL_NEXTEST_WINDOWS,
        build_archive: BUILD_ARCHIVE_WINDOWS,
        capture: HOST_ACCEPTANCE_WINDOWS_CAPTURE,
        observation: CAPABILITY_WINDOWS_OBSERVATION,
        artifact_name: "upstroke-tests-windows",
        artifact_path: "${{ runner.temp }}/upstroke-tests-windows.tar.zst",
        step_env: [(TEMP_FOLDS_CASE_KEY, "1")],
    },
];

pub(super) struct TestJob {
    pub(super) id: &'static str,
    pub(super) build_job: &'static str,
    pub(super) runner: &'static str,
    pub(super) toolchain: &'static str,
    pub(super) shards: usize,
    pub(super) install_nextest: &'static str,
    pub(super) artifact_name: &'static str,
    pub(super) run_shard: &'static str,
    pub(super) step_env: [(&'static str, &'static str); 1],
}

pub(super) const TEST_JOBS: [TestJob; 2] = [
    TestJob {
        id: "test-linux",
        build_job: "build-tests-linux",
        runner: "ubuntu-latest",
        toolchain: "${{ needs.build-tests-linux.outputs.rust_version }}",
        shards: 4,
        install_nextest: INSTALL_NEXTEST_LINUX,
        artifact_name: "upstroke-tests-linux",
        run_shard: RUN_SHARD_LINUX,
        step_env: [(TEMP_FOLDS_CASE_KEY, "")],
    },
    TestJob {
        id: "test-macos",
        build_job: "build-tests-macos",
        runner: "macos-latest",
        toolchain: "${{ needs.build-tests-macos.outputs.rust_version }}",
        shards: 8,
        install_nextest: INSTALL_NEXTEST_MACOS,
        artifact_name: "upstroke-tests-macos",
        run_shard: RUN_SHARD_MACOS,
        step_env: [(TEMP_FOLDS_CASE_KEY, "1")],
    },
];

pub(super) const RETIRED_TEST_JOB: &str = "test";

pub(super) const MSRV_JOB: &str = "msrv";
pub(super) const MSRV_COMMAND: &str =
    "cargo check --locked --target ${{ matrix.target }} --all-targets --all-features";
pub(super) const MSRV_MATRIX_FIELDS: [&str; 1] = ["include"];
pub(super) const MSRV_ENTRY_KEYS: [&str; 2] = ["os", "target"];
pub(super) const MSRV_RUNS_ON: &str = "${{ matrix.os }}";
pub(super) const MSRV_TOOLCHAIN_TARGETS: &str = "${{ matrix.target }}";

pub(super) const RUSTFLAGS_KEY: &str = "RUSTFLAGS";
pub(super) const RUSTFLAGS_VALUE: &str = "-D warnings";
pub(super) const ENCODED_RUSTFLAGS_KEY: &str = "CARGO_ENCODED_RUSTFLAGS";

pub(super) const CLASSIFY_JOB: &str = "classify";
pub(super) const CLASSIFY_RUNNER: &str = "ubuntu-latest";
pub(super) const CLASSIFY_TIMEOUT_MINUTES: i64 = 5;
pub(super) const CLASSIFY_OUTPUT_EXPR: &str = "${{ steps.classify.outputs.mode }}";
pub(super) const CLASSIFY_SCRIPT: &str = "bash .github/scripts/classify-ci-paths.sh";
pub(super) const CLASSIFY_STEP_ID: &str = "classify";
pub(super) const CLASSIFY_STEP_ENV: [(&str, &str); 3] = [
    ("EVENT_NAME", "${{ github.event_name }}"),
    ("PR_BASE_SHA", "${{ github.event.pull_request.base.sha }}"),
    ("PR_HEAD_SHA", "${{ github.event.pull_request.head.sha }}"),
];
pub(super) const CLASSIFY_JOB_FIELDS: [&str; 5] =
    ["name", "outputs", "runs-on", "steps", "timeout-minutes"];
pub(super) const CLASSIFY_RUN_STEP_FIELDS: [&str; 5] = ["env", "id", "name", "run", "shell"];

pub(super) const FINDINGS_GATES_JOB: &str = "findings-gates";
pub(super) const FINDINGS_GATES_RUNNER: &str = "ubuntu-latest";
pub(super) const FINDINGS_GATES_TIMEOUT_MINUTES: i64 = 15;
pub(super) const FINDINGS_GATES_CONDITION: &str =
    "github.event_name == 'pull_request' && needs.classify.outputs.mode == 'findings_only'";
pub(super) const FINDINGS_GATES_JOB_FIELDS: [&str; 6] =
    ["if", "name", "needs", "runs-on", "steps", "timeout-minutes"];

pub(super) const HEAVY_GATE_CONDITION: &str =
    "github.event_name != 'pull_request' || needs.classify.outputs.mode != 'findings_only'";

pub(super) const AGGREGATE_JOB: &str = "merge-gate";
pub(super) const REQUIRED_CONTEXT: &str = "upstroke-ci";
pub(super) const AGGREGATE_EXTRA_ENV: [(&str, &str); 2] = [
    ("EVENT_NAME", "${{ github.event_name }}"),
    ("CLASSIFY_MODE", "${{ needs.classify.outputs.mode }}"),
];

pub(super) const AGGREGATE_SCRIPT: &str = r#"failed=0
if [[ "$CLASSIFY_RESULT" != "success" ]]; then
  echo "CLASSIFY did not succeed: $CLASSIFY_RESULT" >&2
  failed=1
fi
if [[ "$EVENT_NAME" == "pull_request" && "$CLASSIFY_MODE" == "findings_only" ]]; then
  if [[ "$FINDINGS_GATES_RESULT" != "success" ]]; then
    echo "FINDINGS_GATES did not succeed: $FINDINGS_GATES_RESULT" >&2
    failed=1
  fi
  for gate in LINT LINT_WINDOWS LINT_MACOS MSRV BUILD_TESTS_LINUX BUILD_TESTS_MACOS BUILD_TESTS_WINDOWS TEST_LINUX TEST_MACOS TEST_WINDOWS_HOSTED; do
    result_var="${gate}_RESULT"
    result="${!result_var}"
    if [[ "$result" != "skipped" && "$result" != "success" ]]; then
      echo "$gate did not skip or succeed on findings_only PR: $result" >&2
      failed=1
    fi
  done
else
  for gate in LINT LINT_WINDOWS LINT_MACOS MSRV BUILD_TESTS_LINUX BUILD_TESTS_MACOS BUILD_TESTS_WINDOWS TEST_LINUX TEST_MACOS TEST_WINDOWS_HOSTED; do
    result_var="${gate}_RESULT"
    result="${!result_var}"
    if [[ "$result" != "success" ]]; then
      echo "$gate did not succeed: $result" >&2
      failed=1
    fi
  done
fi
exit "$failed"
"#;

pub(super) const GATE_JOB_FIELDS: [&str; 6] =
    ["if", "name", "needs", "runs-on", "steps", "timeout-minutes"];

pub(super) const BUILD_TESTS_UNIX_JOB_FIELDS: [&str; 7] = [
    "if",
    "name",
    "needs",
    "outputs",
    "runs-on",
    "steps",
    "timeout-minutes",
];

pub(super) const STEP_FIELDS: [&str; 5] = ["name", "run", "shell", "uses", "with"];

pub(super) const DOWNLOAD_FIRST_TRY_FIELDS: [&str; 6] = [
    "continue-on-error",
    "id",
    "name",
    "timeout-minutes",
    "uses",
    "with",
];

pub(super) const DOWNLOAD_SECOND_TRY_FIELDS: [&str; 5] =
    ["if", "name", "timeout-minutes", "uses", "with"];

pub(super) const DOWNLOAD_FIRST_TRY_ID: &str = "download";

pub(super) const DOWNLOAD_SECOND_TRY_CONDITION: &str =
    "steps.download.outcome != 'success' || steps.download.outputs.download-path == ''";

pub(super) const DOWNLOAD_TRY_TIMEOUT_MINUTES: i64 = 3;

pub(super) const RECORD_RUST_VERSION_STEP_FIELDS: [&str; 4] = ["id", "name", "run", "shell"];

pub(super) const TEMP_FOLDS_CASE_KEY: &str = "UPSTROKE_TEST_TEMP_FOLDS_CASE";

pub(super) const TEST_WINDOWS_STEP_ENV: [(&str, &str); 1] = [(TEMP_FOLDS_CASE_KEY, "1")];

pub(super) const TEST_STEP_FIELDS: [&str; 6] = ["env", "name", "run", "shell", "uses", "with"];

pub(super) const AGGREGATE_STEP_FIELDS: [&str; 4] = ["env", "name", "run", "shell"];

pub(super) const AGGREGATE_JOB_FIELDS: [&str; 6] =
    ["if", "name", "needs", "runs-on", "steps", "timeout-minutes"];

pub(super) const TEST_JOB_FIELDS: [&str; 7] = [
    "if",
    "name",
    "needs",
    "runs-on",
    "steps",
    "strategy",
    "timeout-minutes",
];

pub(super) const TEST_WINDOWS_HOSTED_JOB_FIELDS: [&str; 7] = [
    "if",
    "name",
    "needs",
    "runs-on",
    "steps",
    "strategy",
    "timeout-minutes",
];

pub(super) const MSRV_JOB_FIELDS: [&str; 7] = [
    "if",
    "name",
    "needs",
    "runs-on",
    "steps",
    "strategy",
    "timeout-minutes",
];

pub(super) const OPTIONAL_DEFAULTS_FIELD: [&str; 1] = ["defaults"];

pub(super) const WORKFLOW_FIELDS: [&str; 6] =
    ["concurrency", "env", "jobs", "name", "on", "permissions"];

pub(super) const DEFAULTS_FIELDS: [&str; 1] = ["run"];
pub(super) const DEFAULTS_RUN_FIELDS: [&str; 1] = ["shell"];

pub(super) const WORKFLOW_ENV: [(&str, &str); 2] = [
    ("CARGO_TERM_COLOR", "always"),
    (RUSTFLAGS_KEY, RUSTFLAGS_VALUE),
];

pub(super) const WORKFLOW_PERMISSIONS: [(&str, &str); 1] = [("contents", "read")];

pub(super) const OVERRIDING_REPO_FILES: [&str; 6] = [
    "rust-toolchain.toml",
    "rust-toolchain",
    ".cargo/config.toml",
    ".cargo/config",
    "rustfmt.toml",
    ".rustfmt.toml",
];

pub(super) const TOOLCHAIN_ACTION: &str = "dtolnay/rust-toolchain@";
pub(super) const STABLE_TOOLCHAIN: &str = "stable";

pub(super) const KNOWN_SHELLS: [&str; 6] = ["bash", "cmd", "powershell", "pwsh", "python", "sh"];

pub(super) const AGGREGATE_SHELL: &str = "bash";

pub(super) struct CiTarget {
    pub(super) runner: &'static str,
    pub(super) check_runner: &'static str,
    pub(super) msrv_runner: &'static str,
    pub(super) clippy_gate: &'static str,
    pub(super) triple: &'static str,
    pub(super) default_shell: &'static str,
    pub(super) keys: &'static [(&'static str, &'static str)],
    pub(super) flags: &'static [&'static str],
    pub(super) per_invocation_flags: &'static [&'static [&'static str]],
}

pub(super) const CI_TARGETS: [CiTarget; 3] = [
    CiTarget {
        runner: "ubuntu-latest",
        check_runner: "ubuntu-latest",
        msrv_runner: "ubuntu-latest",
        clippy_gate: CLIPPY_GATE,
        default_shell: "bash",
        triple: "x86_64-unknown-linux-gnu",
        keys: &[
            ("target_os", "linux"),
            ("target_family", "unix"),
            ("target_env", "gnu"),
            ("target_arch", "x86_64"),
            ("target_vendor", "unknown"),
            ("target_pointer_width", "64"),
            ("target_endian", "little"),
        ],
        flags: &["unix"],
        per_invocation_flags: &[&[], &["test"]],
    },
    CiTarget {
        runner: "macos-latest",
        check_runner: "ubuntu-latest",
        msrv_runner: "macos-latest",
        clippy_gate: CLIPPY_GATE_MACOS_CROSS,
        default_shell: "bash",
        triple: "aarch64-apple-darwin",
        keys: &[
            ("target_os", "macos"),
            ("target_family", "unix"),
            ("target_env", ""),
            ("target_arch", "aarch64"),
            ("target_vendor", "apple"),
            ("target_pointer_width", "64"),
            ("target_endian", "little"),
        ],
        flags: &["unix"],
        per_invocation_flags: &[&[], &["test"]],
    },
    CiTarget {
        runner: "windows-latest",
        check_runner: "windows-latest",
        msrv_runner: "windows-latest",
        clippy_gate: CLIPPY_GATE,
        default_shell: "pwsh",
        triple: "x86_64-pc-windows-msvc",
        keys: &[
            ("target_os", "windows"),
            ("target_family", "windows"),
            ("target_env", "msvc"),
            ("target_arch", "x86_64"),
            ("target_vendor", "pc"),
            ("target_pointer_width", "64"),
            ("target_endian", "little"),
        ],
        flags: &["windows"],
        per_invocation_flags: &[&[], &["test"]],
    },
];
