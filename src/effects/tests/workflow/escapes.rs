#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

pub(in crate::effects::tests) struct WorkflowEscape {
    pub(in crate::effects::tests) name: &'static str,
    pub(in crate::effects::tests) escape: &'static str,
    pub(in crate::effects::tests) job: Option<&'static str>,
    pub(in crate::effects::tests) anchor: &'static str,
    pub(in crate::effects::tests) replacement: &'static str,
    pub(in crate::effects::tests) refused_as: &'static str,
}

pub(in crate::effects::tests) const WORKFLOW_ESCAPES: &[WorkflowEscape] = &[
    WorkflowEscape {
        name: "MUT-GATE-ECHOED",
        escape: "the job echoes the gate command and succeeds without running Clippy",
        job: Some("lint-macos"),
        anchor: "      - run: cargo clippy --target aarch64-apple-darwin --all-targets --all-features -- -D warnings\n",
        replacement: "      - run: echo cargo clippy --target aarch64-apple-darwin --all-targets --all-features -- -D warnings\n",
        refused_as: "no-gate-job",
    },
    WorkflowEscape {
        name: "MUT-GATE-JOB-DISABLED",
        escape: "a job-level `if: false` skips the gate",
        job: Some("lint-windows"),
        anchor: "    if: github.event_name != 'pull_request' || needs.classify.outputs.mode != 'findings_only'\n",
        replacement: "    if: false\n",
        refused_as: "gate-condition",
    },
    WorkflowEscape {
        name: "MUT-GATE-JOB-DISABLED-EXPRESSION",
        escape: "an expression `if: ${{ false }}` disables the gate",
        job: Some("lint-macos"),
        anchor: "    if: github.event_name != 'pull_request' || needs.classify.outputs.mode != 'findings_only'\n",
        replacement: "    if: ${{ false }}\n",
        refused_as: "gate-condition",
    },
    WorkflowEscape {
        name: "MUT-GATE-JOB-ABSOLVED",
        escape: "`continue-on-error: true` at job level",
        job: Some("lint"),
        anchor: "    runs-on: ubuntu-latest\n",
        replacement: "    runs-on: ubuntu-latest\n    continue-on-error: true\n",
        refused_as: "unexpected-job-field",
    },
    WorkflowEscape {
        name: "MUT-GATE-STEP-ABSOLVED",
        escape: "`continue-on-error: true` on the Clippy step",
        job: Some("lint-windows"),
        anchor: "      - run: cargo clippy --all-targets --all-features -- -D warnings\n",
        replacement: "      - run: cargo clippy --all-targets --all-features -- -D warnings\n\
                      \x20       continue-on-error: true\n",
        refused_as: "unexpected-step-field",
    },
    WorkflowEscape {
        name: "MUT-GATE-STEP-RETARGETED",
        escape: "a step-level `CARGO_BUILD_TARGET` retargets Windows Clippy to Linux",
        job: Some("lint-windows"),
        anchor: "      - run: cargo clippy --all-targets --all-features -- -D warnings\n",
        replacement: "      - run: cargo clippy --all-targets --all-features -- -D warnings\n\
                      \x20       env:\n\
                      \x20         CARGO_BUILD_TARGET: x86_64-unknown-linux-gnu\n",
        refused_as: "unexpected-step-field",
    },
    WorkflowEscape {
        name: "MUT-GATE-STEP-CUSTOM-SHELL",
        escape: "a custom `shell: 'true'` skips executing the script",
        job: Some("lint-macos"),
        anchor: "      - run: cargo clippy --target aarch64-apple-darwin --all-targets --all-features -- -D warnings\n",
        replacement: "      - run: cargo clippy --target aarch64-apple-darwin --all-targets --all-features -- -D warnings\n\
                      \x20       shell: 'true'\n",
        refused_as: "step-shell",
    },
    WorkflowEscape {
        name: "MUT-WORKFLOW-DEFAULT-SHELL-SWAPPED",
        escape: "a workflow-level `defaults.run.shell` swaps the shell under every job",
        job: None,
        anchor: "\njobs:\n",
        replacement: "\ndefaults:\n  run:\n    shell: pwsh\n\njobs:\n",
        refused_as: "step-shell",
    },
    WorkflowEscape {
        name: "MUT-TEST-MATRIX-EXCLUDED",
        escape: "an `exclude:` entry added beside `test-macos`'s `include:` list",
        job: Some("test-macos"),
        anchor: "        include:\n",
        replacement: "        exclude:\n\
                      \x20         - leg: \"macos-latest, 1 of 8\"\n\
                      \x20       include:\n",
        refused_as: "test-job-matrix",
    },
    WorkflowEscape {
        name: "MUT-AGGREGATE-STEM-COLLISION",
        escape: "two job ids normalising to one gate variable stem",
        job: None,
        anchor: "  merge-gate:\n",
        replacement: "  lint_windows:\n\
                      \x20   name: lint (collision)\n\
                      \x20   runs-on: ubuntu-latest\n\
                      \x20   timeout-minutes: 5\n\
                      \x20   steps:\n\
                      \x20     - run: echo collision\n\
                      \n\
                      \x20 merge-gate:\n",
        refused_as: "aggregate-stem-collision",
    },
    WorkflowEscape {
        name: "MUT-GATE-RUNNER-DRIFT",
        escape: "`lint-macos` moved onto `windows-latest`",
        job: Some("lint-macos"),
        anchor: "    runs-on: ubuntu-latest\n",
        replacement: "    runs-on: windows-latest\n",
        refused_as: "no-gate-job",
    },
    WorkflowEscape {
        name: "MUT-GATE-CROSS-TARGET-DROPPED",
        escape: "`lint-macos` drops `--target aarch64-apple-darwin`",
        job: Some("lint-macos"),
        anchor: "      - run: cargo clippy --target aarch64-apple-darwin --all-targets --all-features -- -D warnings\n",
        replacement: "      - run: cargo clippy --all-targets --all-features -- -D warnings\n",
        refused_as: "no-gate-job",
    },
    WorkflowEscape {
        name: "MUT-GATE-TOOLCHAIN-TARGET-DROPPED",
        escape: "`lint-macos` toolchain drops `targets: aarch64-apple-darwin`",
        job: Some("lint-macos"),
        anchor: "          targets: aarch64-apple-darwin\n",
        replacement: "",
        refused_as: "gate-toolchain-target",
    },
    WorkflowEscape {
        name: "MUT-AGGREGATE-NEEDS-DROPPED",
        escape: "`merge-gate` drops `lint-windows` from `needs:`",
        job: Some("merge-gate"),
        anchor: "    needs: [classify, findings-gates, lint, lint-windows, lint-macos, msrv, build-tests-linux, build-tests-macos, build-tests-windows, test-linux, test-macos, test-windows-hosted]\n",
        replacement: "    needs: [classify, findings-gates, lint, lint-macos, msrv, build-tests-linux, build-tests-macos, build-tests-windows, test-linux, test-macos, test-windows-hosted]\n",
        refused_as: "aggregate-needs",
    },
    WorkflowEscape {
        name: "MUT-AGGREGATE-DROPS-TEST-MACOS",
        escape: "`merge-gate` drops `test-macos` from `needs:`",
        job: Some("merge-gate"),
        anchor: "    needs: [classify, findings-gates, lint, lint-windows, lint-macos, msrv, build-tests-linux, build-tests-macos, build-tests-windows, test-linux, test-macos, test-windows-hosted]\n",
        replacement: "    needs: [classify, findings-gates, lint, lint-windows, lint-macos, msrv, build-tests-linux, build-tests-macos, build-tests-windows, test-linux, test-windows-hosted]\n",
        refused_as: "aggregate-needs",
    },
    WorkflowEscape {
        name: "MUT-AGGREGATE-DROPS-BUILD-TESTS-MACOS",
        escape: "`merge-gate` drops `build-tests-macos` from `needs:`",
        job: Some("merge-gate"),
        anchor: "    needs: [classify, findings-gates, lint, lint-windows, lint-macos, msrv, build-tests-linux, build-tests-macos, build-tests-windows, test-linux, test-macos, test-windows-hosted]\n",
        replacement: "    needs: [classify, findings-gates, lint, lint-windows, lint-macos, msrv, build-tests-linux, build-tests-windows, test-linux, test-macos, test-windows-hosted]\n",
        refused_as: "aggregate-needs",
    },
    WorkflowEscape {
        name: "MUT-AGGREGATE-ENV-DECOY",
        escape: "`LINT_MACOS_RESULT` reads `needs.lint-windows.result`",
        job: Some("merge-gate"),
        anchor: "          LINT_MACOS_RESULT: ${{ needs.lint-macos.result }}\n",
        replacement: "          LINT_MACOS_RESULT: ${{ needs.lint-windows.result }}\n",
        refused_as: "aggregate-env",
    },
    WorkflowEscape {
        name: "MUT-AGGREGATE-LOOP-DECOY",
        escape: "the aggregate loop drops `LINT_MACOS` while mentioning it in a trailing comment",
        job: Some("merge-gate"),
        anchor: "          else\n            for gate in LINT LINT_WINDOWS LINT_MACOS MSRV BUILD_TESTS_LINUX BUILD_TESTS_MACOS BUILD_TESTS_WINDOWS TEST_LINUX TEST_MACOS TEST_WINDOWS_HOSTED; do\n",
        replacement: "          else\n            for gate in LINT LINT_WINDOWS MSRV BUILD_TESTS_LINUX BUILD_TESTS_MACOS BUILD_TESTS_WINDOWS TEST_LINUX TEST_MACOS TEST_WINDOWS_HOSTED; do : LINT_MACOS\n",
        refused_as: "aggregate-loop",
    },
    WorkflowEscape {
        name: "MUT-AGGREGATE-ALWAYS-DROPPED",
        escape: "`merge-gate` changes `if: always()` to `if: success()`",
        job: Some("merge-gate"),
        anchor: "    if: always()\n",
        replacement: "    if: success()\n",
        refused_as: "aggregate-condition",
    },
    WorkflowEscape {
        name: "MUT-AGGREGATE-CONTEXT-RENAMED",
        escape: "`merge-gate` publishes a different required check context name",
        job: Some("merge-gate"),
        anchor: "    name: upstroke-ci\n",
        replacement: "    name: upstroke-ci-aggregate\n",
        refused_as: "aggregate-context-name",
    },
    WorkflowEscape {
        name: "MUT-DUPLICATE-KEY",
        escape: "a duplicated `runs-on:` key inside `lint-windows`",
        job: Some("lint-windows"),
        anchor: "    runs-on: windows-latest\n",
        replacement: "    runs-on: windows-latest\n    runs-on: ubuntu-latest\n",
        refused_as: "parse",
    },
    WorkflowEscape {
        name: "MUT-CI-NEXTEST-STEP-DELETED",
        escape: "`test-linux` drops its nextest execution step",
        job: Some("test-linux"),
        anchor: "      - name: Run test shard\n\
                 \x20       env:\n\
                 \x20         UPSTROKE_TEST_TEMP_FOLDS_CASE: \"\"\n\
                 \x20       run: |\n\
                 \x20         \"$RUNNER_TEMP/nextest-bin/cargo-nextest\" nextest run --profile ci --archive-file \"$RUNNER_TEMP/upstroke-tests-linux.tar.zst\" --workspace-remap \"$GITHUB_WORKSPACE\" --partition \"count:${{ matrix.partition }}\"\n",
        replacement: "",
        refused_as: "test-job-command",
    },
    WorkflowEscape {
        name: "MUT-CI-TEST-JOB-SKIPPED",
        escape: "`test-linux` disabled with `if: false`",
        job: Some("test-linux"),
        anchor: "    if: github.event_name != 'pull_request' || needs.classify.outputs.mode != 'findings_only'\n",
        replacement: "    if: false\n",
        refused_as: "test-job-condition",
    },
    WorkflowEscape {
        name: "MUT-CI-TEST-NEEDS-DROPS-BUILD",
        escape: "`test-linux` drops `build-tests-linux` from `needs:`",
        job: Some("test-linux"),
        anchor: "    needs: [classify, build-tests-linux]\n",
        replacement: "    needs: [classify]\n",
        refused_as: "test-job-needs",
    },
    WorkflowEscape {
        name: "MUT-CI-STOPS-INSTALLING-CLIPPY",
        escape: "`test-linux` stops installing `clippy`, breaking `clippy-driver` fixtures",
        job: Some("test-linux"),
        anchor: "          components: clippy\n",
        replacement: "",
        refused_as: "test-job-toolchain",
    },
    WorkflowEscape {
        name: "MUT-CI-TEST-MATRIX-NARROWED",
        escape: "`test-linux` drops partition `4/4`",
        job: Some("test-linux"),
        anchor: "          - leg: \"ubuntu-latest, 4 of 4\"\n\
                 \x20           partition: \"4/4\"\n",
        replacement: "",
        refused_as: "test-job-matrix",
    },
    WorkflowEscape {
        name: "MUT-CI-TEST-PARTITION-DUPLICATED",
        escape: "`test-macos` runs `1/8` twice instead of `2/8`",
        job: Some("test-macos"),
        anchor: "          - leg: \"macos-latest, 2 of 8\"\n\
                 \x20           partition: \"2/8\"\n",
        replacement: "          - leg: \"macos-latest, 2 of 8\"\n\
                      \x20           partition: \"1/8\"\n",
        refused_as: "test-job-matrix",
    },
    WorkflowEscape {
        name: "MUT-TEST-RUN-RETARGETED",
        escape: "`test-linux` identity step checks out `master`",
        job: Some("test-linux"),
        anchor: "          git config --global user.name \"upstroke CI\"\n",
        replacement: "          git config --global user.name \"upstroke CI\"\n\
                      \x20         git fetch origin master\n\
                      \x20         git checkout --detach FETCH_HEAD\n",
        refused_as: "test-job-run-script",
    },
    WorkflowEscape {
        name: "MUT-TEST-CASEFOLD-DECLARATION-DROPPED",
        escape: "`test-macos` drops `UPSTROKE_TEST_TEMP_FOLDS_CASE`",
        job: Some("test-macos"),
        anchor: "      - name: Run test shard\n\
                 \x20       env:\n\
                 \x20         UPSTROKE_TEST_TEMP_FOLDS_CASE: \"1\"\n",
        replacement: "      - name: Run test shard\n",
        refused_as: "test-step-env",
    },
    WorkflowEscape {
        name: "MUT-TEST-CASEFOLD-DECLARED-ON-THE-WRONG-LEG",
        escape: "`test-linux` declares `UPSTROKE_TEST_TEMP_FOLDS_CASE: \"1\"`",
        job: Some("test-linux"),
        anchor: "        env:\n\
                 \x20         UPSTROKE_TEST_TEMP_FOLDS_CASE: \"\"\n",
        replacement: "        env:\n\
                      \x20         UPSTROKE_TEST_TEMP_FOLDS_CASE: \"1\"\n",
        refused_as: "test-step-env",
    },
    WorkflowEscape {
        name: "MUT-TEST-STEP-RETARGETED-THROUGH-THE-ADMITTED-ENV",
        escape: "`test-macos` adds an unmodelled env var to its shard step",
        job: Some("test-macos"),
        anchor: "        env:\n\
                 \x20         UPSTROKE_TEST_TEMP_FOLDS_CASE: \"1\"\n",
        replacement: "        env:\n\
                      \x20         UPSTROKE_TEST_TEMP_FOLDS_CASE: \"1\"\n\
                      \x20         CARGO_BUILD_TARGET: x86_64-unknown-linux-gnu\n",
        refused_as: "test-step-env",
    },
    WorkflowEscape {
        name: "MUT-TEST-NEXTEST-SHA256-DROPPED",
        escape: "`test-macos` skips SHA-256 verification of the downloaded cargo-nextest binary",
        job: Some("test-macos"),
        anchor: "          echo \"0418664e66de28e13d9e2cf8c3e0db947b2f59c6d5133c593538aef4e23f4ca8  $archive\" | shasum -a 256 -c -\n",
        replacement: "",
        refused_as: "test-job-nextest",
    },
    WorkflowEscape {
        name: "MUT-TEST-DOWNLOAD-WRONG-ARTIFACT",
        escape: "`test-macos` downloads the Linux archive instead of the macOS archive",
        job: Some("test-macos"),
        anchor: "      - name: Download test archive\n\
                 \x20       id: download\n\
                 \x20       continue-on-error: true\n\
                 \x20       timeout-minutes: 3\n\
                 \x20       uses: actions/download-artifact@d3f86a106a0bac45b974a628896c90dbdf5c8093 # v4.3.0\n\
                 \x20       with:\n\
                 \x20         name: upstroke-tests-macos\n",
        replacement: "      - name: Download test archive\n\
                      \x20       id: download\n\
                      \x20       continue-on-error: true\n\
                      \x20       timeout-minutes: 3\n\
                      \x20       uses: actions/download-artifact@d3f86a106a0bac45b974a628896c90dbdf5c8093 # v4.3.0\n\
                      \x20       with:\n\
                      \x20         name: upstroke-tests-linux\n",
        refused_as: "test-job-download",
    },
    WorkflowEscape {
        name: "MUT-TEST-CACHE-ADDED-TO-SHARD",
        escape: "adding `Swatinem/rust-cache` to a prebuilt-archive `test-macos` shard",
        job: Some("test-macos"),
        anchor: "      - name: Configure git identity\n",
        replacement: "      - name: Cache cargo\n\
                      \x20       uses: Swatinem/rust-cache@6323deb102c322ba6fcbdcafc7e3dddab59af2b6 # v2.9.2\n\n\
                      \x20     - name: Configure git identity\n",
        refused_as: "test-job-cache",
    },
    WorkflowEscape {
        name: "MUT-BUILD-NEXTEST-SHA256-DROPPED",
        escape: "`build-tests-linux` drops SHA-256 verification of cargo-nextest",
        job: Some("build-tests-linux"),
        anchor: "          echo \"4168dffaa1d41dd9490c7027e4f59fe654d0a139cebcc96bf418d42c7c4b0e31  $archive\" | sha256sum -c -\n",
        replacement: "",
        refused_as: "build-tests-nextest",
    },
    WorkflowEscape {
        name: "MUT-BUILD-ARCHIVE-DROPS-ALL-TARGETS",
        escape: "`build-tests-linux` drops `--all-targets`, omitting binary and integration test targets from the archive",
        job: Some("build-tests-linux"),
        anchor: "          \"$RUNNER_TEMP/nextest-bin/cargo-nextest\" nextest archive --all-targets --all-features --archive-file \"$RUNNER_TEMP/upstroke-tests-linux.tar.zst\"\n",
        replacement: "          \"$RUNNER_TEMP/nextest-bin/cargo-nextest\" nextest archive --all-features --archive-file \"$RUNNER_TEMP/upstroke-tests-linux.tar.zst\"\n",
        refused_as: "build-tests-command",
    },
    WorkflowEscape {
        name: "MUT-BUILD-UPLOAD-UNPINNED",
        escape: "`build-tests-linux` floats `actions/upload-artifact@v4`",
        job: Some("build-tests-linux"),
        anchor: "        uses: actions/upload-artifact@ea165f8d65b6e75b540449e92b4886f43607fa02 # v4.6.2\n",
        replacement: "        uses: actions/upload-artifact@v4\n",
        refused_as: "unpinned-action",
    },
    WorkflowEscape {
        name: "MUT-BUILD-UPLOAD-WRONG-RETENTION",
        escape: "`build-tests-macos` widens artifact retention past 1 day",
        job: Some("build-tests-macos"),
        anchor: "          retention-days: 1\n",
        replacement: "          retention-days: 30\n",
        refused_as: "build-tests-upload",
    },
    WorkflowEscape {
        name: "MUT-BUILD-CAPTURE-STEP-DELETED",
        escape: "`build-tests-linux` deletes the entire host acceptance capture step",
        job: Some("build-tests-linux"),
        anchor: "      - name: Capture the native host acceptance record\n\
                 \x20       env:\n\
                 \x20         UPSTROKE_TEST_TEMP_FOLDS_CASE: \"\"\n\
                 \x20       run: |\n\
                 \x20         set -o pipefail\n\
                 \x20         log=\"$RUNNER_TEMP/host-acceptance-record.log\"\n\
                 \x20         cargo test --all-features --lib engine::tests::host_acceptance_record -- --ignored --exact --nocapture | tee \"$log\"\n\
                 \x20         if ! grep -qx 'test engine::tests::host_acceptance_record \\.\\.\\. ok' \"$log\" || ! grep -q '^test result: ok\\. 1 passed; 0 failed; 0 ignored; ' \"$log\"; then echo \"the capture did not run exactly the one host acceptance test to a pass\" >&2; exit 1; fi\n\
                 \x20         awk '\n\
                 \x20           $1 == \"UPSTROKE-HOST-ACCEPTANCE-RECORD\" { f[++m] = $0 }\n\
                 \x20           END {\n\
                 \x20             nb = split(f[1], b, \" \"); ne = split(f[m], e, \" \")\n\
                 \x20             ok = m >= 3 && nb == 7 && ne == 7 && b[2] == \"v1\" && b[3] == \"BEGIN\" && e[2] == \"v1\" && e[3] == \"END\"\n\
                 \x20             ok = ok && b[4] \" \" b[5] \" \" b[6] \" \" b[7] == e[4] \" \" e[5] \" \" e[6] \" \" e[7] && b[5] \"\" == (m - 2) \"\"\n\
                 \x20             for (k = 2; ok && k < m; k++) ok = split(f[k], c, \" \") == 5 && c[2] == \"v1\" && c[3] \"\" == b[4] \"\" && c[4] \"\" == (k - 1) \"\" && length(c[5]) == (k < m - 1 ? 192 : 2 * (b[6] - (b[5] - 1) * 96))\n\
                 \x20             exit !ok\n\
                 \x20           }' \"$log\" || { echo \"the host acceptance record is missing or its framing is incomplete\" >&2; exit 1; }\n\n",
        replacement: "",
        refused_as: "build-tests-capture-command",
    },
    WorkflowEscape {
        name: "MUT-BUILD-CAPTURE-IGNORED-DROPPED",
        escape: "`build-tests-linux` drops `--ignored` from the host acceptance capture",
        job: Some("build-tests-linux"),
        anchor: "          cargo test --all-features --lib engine::tests::host_acceptance_record -- --ignored --exact --nocapture | tee \"$log\"\n",
        replacement: "          cargo test --all-features --lib engine::tests::host_acceptance_record -- --exact --nocapture | tee \"$log\"\n",
        refused_as: "build-tests-capture-command",
    },
    WorkflowEscape {
        name: "MUT-BUILD-CAPABILITY-STEP-DELETED",
        escape: "`build-tests-linux` deletes the entire container capability observation step",
        job: Some("build-tests-linux"),
        anchor: "      - name: Capture the container capability observation\n\
                 \x20       timeout-minutes: 4\n\
                 \x20       env:\n\
                 \x20         UPSTROKE_TEST_TEMP_FOLDS_CASE: \"\"\n\
                 \x20       run: |\n\
                 \x20         set -eo pipefail\n\
                 \x20         log=\"$RUNNER_TEMP/container-capability-record.log\"\n\
                 \x20         cargo test --all-features --lib runner::container::tests::container_capability_record -- --ignored --exact --nocapture | tee \"$log\"\n\
                 \x20         if ! grep -qx 'test runner::container::tests::container_capability_record \\.\\.\\. ok' \"$log\" || ! grep -q '^test result: ok\\. 1 passed; 0 failed; 0 ignored; ' \"$log\"; then echo \"the observation did not run exactly the one container capability test to a pass\" >&2; exit 1; fi\n\
                 \x20         awk '\n\
                 \x20           $1 == \"UPSTROKE-CONTAINER-CAPABILITY-RECORD\" { f[++m] = $0 }\n\
                 \x20           END {\n\
                 \x20             nb = split(f[1], b, \" \"); ne = split(f[m], e, \" \")\n\
                 \x20             ok = m >= 3 && nb == 7 && ne == 7 && b[2] == \"v1\" && b[3] == \"BEGIN\" && e[2] == \"v1\" && e[3] == \"END\"\n\
                 \x20             ok = ok && b[4] \" \" b[5] \" \" b[6] \" \" b[7] == e[4] \" \" e[5] \" \" e[6] \" \" e[7] && b[5] \"\" == (m - 2) \"\"\n\
                 \x20             for (k = 2; ok && k < m; k++) ok = split(f[k], c, \" \") == 5 && c[2] == \"v1\" && c[3] \"\" == b[4] \"\" && c[4] \"\" == (k - 1) \"\" && length(c[5]) == (k < m - 1 ? 192 : 2 * (b[6] - (b[5] - 1) * 96))\n\
                 \x20             exit !ok\n\
                 \x20           }' \"$log\" || { echo \"the container capability record is missing or its framing is incomplete\" >&2; exit 1; }\n\n",
        replacement: "",
        refused_as: "build-tests-capability-command",
    },
    WorkflowEscape {
        name: "MUT-BUILD-CHECKOUT-REF",
        escape: "`build-tests-macos` checks out `ref: master`, building all 8 macOS shards from master instead of the candidate",
        job: Some("build-tests-macos"),
        anchor: "      - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4.4.0\n",
        replacement: "      - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4.4.0\n\
                      \x20       with:\n\
                      \x20         ref: master\n",
        refused_as: "build-tests-checkout",
    },
    WorkflowEscape {
        name: "MUT-BUILD-RUN-RETARGETED",
        escape: "`build-tests-linux` identity step fetches and checks out `master` before building the archive",
        job: Some("build-tests-linux"),
        anchor: "          git config --global user.name \"upstroke CI\"\n",
        replacement: "          git config --global user.name \"upstroke CI\"\n\
                      \x20         git fetch origin master\n\
                      \x20         git checkout --detach FETCH_HEAD\n",
        refused_as: "build-tests-run-script",
    },
    WorkflowEscape {
        name: "MUT-BUILD-MISSING",
        escape: "`build-tests-macos` is renamed away so macOS builds nothing",
        job: None,
        anchor: "\n  build-tests-macos:\n",
        replacement: "\n  build-tests-darwin:\n",
        refused_as: "build-tests-missing",
    },
    WorkflowEscape {
        name: "MUT-BUILD-NEEDS-DROPPED",
        escape: "`build-tests-linux` drops `classify` from `needs:`",
        job: Some("build-tests-linux"),
        anchor: "    needs: [classify]\n",
        replacement: "    needs: []\n",
        refused_as: "build-tests-needs",
    },
    WorkflowEscape {
        name: "MUT-BUILD-CONDITION-DISABLED",
        escape: "`build-tests-linux` sets `if: false` so it never builds",
        job: Some("build-tests-linux"),
        anchor: "    if: github.event_name != 'pull_request' || needs.classify.outputs.mode != 'findings_only'\n",
        replacement: "    if: false\n",
        refused_as: "build-tests-condition",
    },
    WorkflowEscape {
        name: "MUT-BUILD-NAME-CHANGED",
        escape: "`build-tests-linux` changes its display name",
        job: Some("build-tests-linux"),
        anchor: "    name: build-tests (ubuntu-latest)\n",
        replacement: "    name: build-linux\n",
        refused_as: "build-tests-name",
    },
    WorkflowEscape {
        name: "MUT-BUILD-RUNNER-CHANGED",
        escape: "`build-tests-macos` runs on `ubuntu-latest` instead of `macos-latest`",
        job: Some("build-tests-macos"),
        anchor: "    runs-on: macos-latest\n",
        replacement: "    runs-on: ubuntu-latest\n",
        refused_as: "build-tests-runner",
    },
    WorkflowEscape {
        name: "MUT-BUILD-TIMEOUT-RAISED",
        escape: "`build-tests-linux` raises `timeout-minutes` above its pinned 20-minute cap",
        job: Some("build-tests-linux"),
        anchor: "    timeout-minutes: 20\n",
        replacement: "    timeout-minutes: 60\n",
        refused_as: "build-tests-timeout",
    },
    WorkflowEscape {
        name: "MUT-BUILD-CAPTURE-SEPARATED-FROM-ARCHIVE",
        escape: "a pinned `Swatinem/rust-cache` step inserted between `Build test archive` and `Capture the native host acceptance record` breaks immediate adjacency",
        job: Some("build-tests-linux"),
        anchor: "      - name: Capture the native host acceptance record\n",
        replacement: "      - name: Extra cache step\n\
                      \x20       uses: Swatinem/rust-cache@6323deb102c322ba6fcbdcafc7e3dddab59af2b6 # v2.9.2\n\n\
                      \x20     - name: Capture the native host acceptance record\n",
        refused_as: "build-tests-capture-command",
    },
    WorkflowEscape {
        name: "MUT-BUILD-CAPABILITY-SEPARATED-FROM-CAPTURE",
        escape: "a pinned `Swatinem/rust-cache` step inserted between the host acceptance capture and the container capability observation breaks immediate adjacency",
        job: Some("build-tests-linux"),
        anchor: "      - name: Capture the container capability observation\n",
        replacement: "      - name: Extra cache step\n\
                      \x20       uses: Swatinem/rust-cache@6323deb102c322ba6fcbdcafc7e3dddab59af2b6 # v2.9.2\n\n\
                      \x20     - name: Capture the container capability observation\n",
        refused_as: "build-tests-capability-command",
    },
    WorkflowEscape {
        name: "MUT-BUILD-CAPABILITY-ABOVE-CAPTURE",
        escape: "moving the capability observation above the host acceptance capture reverses their required order",
        job: Some("build-tests-linux"),
        anchor: "      - name: Capture the native host acceptance record\n\
                 \x20       env:\n\
                 \x20         UPSTROKE_TEST_TEMP_FOLDS_CASE: \"\"\n\
                 \x20       run: |\n\
                 \x20         set -o pipefail\n\
                 \x20         log=\"$RUNNER_TEMP/host-acceptance-record.log\"\n\
                 \x20         cargo test --all-features --lib engine::tests::host_acceptance_record -- --ignored --exact --nocapture | tee \"$log\"\n\
                 \x20         if ! grep -qx 'test engine::tests::host_acceptance_record \\.\\.\\. ok' \"$log\" || ! grep -q '^test result: ok\\. 1 passed; 0 failed; 0 ignored; ' \"$log\"; then echo \"the capture did not run exactly the one host acceptance test to a pass\" >&2; exit 1; fi\n\
                 \x20         awk '\n\
                 \x20           $1 == \"UPSTROKE-HOST-ACCEPTANCE-RECORD\" { f[++m] = $0 }\n\
                 \x20           END {\n\
                 \x20             nb = split(f[1], b, \" \"); ne = split(f[m], e, \" \")\n\
                 \x20             ok = m >= 3 && nb == 7 && ne == 7 && b[2] == \"v1\" && b[3] == \"BEGIN\" && e[2] == \"v1\" && e[3] == \"END\"\n\
                 \x20             ok = ok && b[4] \" \" b[5] \" \" b[6] \" \" b[7] == e[4] \" \" e[5] \" \" e[6] \" \" e[7] && b[5] \"\" == (m - 2) \"\"\n\
                 \x20             for (k = 2; ok && k < m; k++) ok = split(f[k], c, \" \") == 5 && c[2] == \"v1\" && c[3] \"\" == b[4] \"\" && c[4] \"\" == (k - 1) \"\" && length(c[5]) == (k < m - 1 ? 192 : 2 * (b[6] - (b[5] - 1) * 96))\n\
                 \x20             exit !ok\n\
                 \x20           }' \"$log\" || { echo \"the host acceptance record is missing or its framing is incomplete\" >&2; exit 1; }\n\n\
                 \x20     - name: Capture the container capability observation\n\
                 \x20       timeout-minutes: 4\n\
                 \x20       env:\n\
                 \x20         UPSTROKE_TEST_TEMP_FOLDS_CASE: \"\"\n\
                 \x20       run: |\n\
                 \x20         set -eo pipefail\n\
                 \x20         log=\"$RUNNER_TEMP/container-capability-record.log\"\n\
                 \x20         cargo test --all-features --lib runner::container::tests::container_capability_record -- --ignored --exact --nocapture | tee \"$log\"\n\
                 \x20         if ! grep -qx 'test runner::container::tests::container_capability_record \\.\\.\\. ok' \"$log\" || ! grep -q '^test result: ok\\. 1 passed; 0 failed; 0 ignored; ' \"$log\"; then echo \"the observation did not run exactly the one container capability test to a pass\" >&2; exit 1; fi\n\
                 \x20         awk '\n\
                 \x20           $1 == \"UPSTROKE-CONTAINER-CAPABILITY-RECORD\" { f[++m] = $0 }\n\
                 \x20           END {\n\
                 \x20             nb = split(f[1], b, \" \"); ne = split(f[m], e, \" \")\n\
                 \x20             ok = m >= 3 && nb == 7 && ne == 7 && b[2] == \"v1\" && b[3] == \"BEGIN\" && e[2] == \"v1\" && e[3] == \"END\"\n\
                 \x20             ok = ok && b[4] \" \" b[5] \" \" b[6] \" \" b[7] == e[4] \" \" e[5] \" \" e[6] \" \" e[7] && b[5] \"\" == (m - 2) \"\"\n\
                 \x20             for (k = 2; ok && k < m; k++) ok = split(f[k], c, \" \") == 5 && c[2] == \"v1\" && c[3] \"\" == b[4] \"\" && c[4] \"\" == (k - 1) \"\" && length(c[5]) == (k < m - 1 ? 192 : 2 * (b[6] - (b[5] - 1) * 96))\n\
                 \x20             exit !ok\n\
                 \x20           }' \"$log\" || { echo \"the container capability record is missing or its framing is incomplete\" >&2; exit 1; }\n",
        replacement: "      - name: Capture the container capability observation\n\
                      \x20       timeout-minutes: 4\n\
                      \x20       env:\n\
                      \x20         UPSTROKE_TEST_TEMP_FOLDS_CASE: \"\"\n\
                      \x20       run: |\n\
                      \x20         set -eo pipefail\n\
                      \x20         log=\"$RUNNER_TEMP/container-capability-record.log\"\n\
                      \x20         cargo test --all-features --lib runner::container::tests::container_capability_record -- --ignored --exact --nocapture | tee \"$log\"\n\
                      \x20         if ! grep -qx 'test runner::container::tests::container_capability_record \\.\\.\\. ok' \"$log\" || ! grep -q '^test result: ok\\. 1 passed; 0 failed; 0 ignored; ' \"$log\"; then echo \"the observation did not run exactly the one container capability test to a pass\" >&2; exit 1; fi\n\
                      \x20         awk '\n\
                      \x20           $1 == \"UPSTROKE-CONTAINER-CAPABILITY-RECORD\" { f[++m] = $0 }\n\
                      \x20           END {\n\
                      \x20             nb = split(f[1], b, \" \"); ne = split(f[m], e, \" \")\n\
                      \x20             ok = m >= 3 && nb == 7 && ne == 7 && b[2] == \"v1\" && b[3] == \"BEGIN\" && e[2] == \"v1\" && e[3] == \"END\"\n\
                      \x20             ok = ok && b[4] \" \" b[5] \" \" b[6] \" \" b[7] == e[4] \" \" e[5] \" \" e[6] \" \" e[7] && b[5] \"\" == (m - 2) \"\"\n\
                      \x20             for (k = 2; ok && k < m; k++) ok = split(f[k], c, \" \") == 5 && c[2] == \"v1\" && c[3] \"\" == b[4] \"\" && c[4] \"\" == (k - 1) \"\" && length(c[5]) == (k < m - 1 ? 192 : 2 * (b[6] - (b[5] - 1) * 96))\n\
                      \x20             exit !ok\n\
                      \x20           }' \"$log\" || { echo \"the container capability record is missing or its framing is incomplete\" >&2; exit 1; }\n\n\
                      \x20     - name: Capture the native host acceptance record\n\
                      \x20       env:\n\
                      \x20         UPSTROKE_TEST_TEMP_FOLDS_CASE: \"\"\n\
                      \x20       run: |\n\
                      \x20         set -o pipefail\n\
                      \x20         log=\"$RUNNER_TEMP/host-acceptance-record.log\"\n\
                      \x20         cargo test --all-features --lib engine::tests::host_acceptance_record -- --ignored --exact --nocapture | tee \"$log\"\n\
                      \x20         if ! grep -qx 'test engine::tests::host_acceptance_record \\.\\.\\. ok' \"$log\" || ! grep -q '^test result: ok\\. 1 passed; 0 failed; 0 ignored; ' \"$log\"; then echo \"the capture did not run exactly the one host acceptance test to a pass\" >&2; exit 1; fi\n\
                      \x20         awk '\n\
                      \x20           $1 == \"UPSTROKE-HOST-ACCEPTANCE-RECORD\" { f[++m] = $0 }\n\
                      \x20           END {\n\
                      \x20             nb = split(f[1], b, \" \"); ne = split(f[m], e, \" \")\n\
                      \x20             ok = m >= 3 && nb == 7 && ne == 7 && b[2] == \"v1\" && b[3] == \"BEGIN\" && e[2] == \"v1\" && e[3] == \"END\"\n\
                      \x20             ok = ok && b[4] \" \" b[5] \" \" b[6] \" \" b[7] == e[4] \" \" e[5] \" \" e[6] \" \" e[7] && b[5] \"\" == (m - 2) \"\"\n\
                      \x20             for (k = 2; ok && k < m; k++) ok = split(f[k], c, \" \") == 5 && c[2] == \"v1\" && c[3] \"\" == b[4] \"\" && c[4] \"\" == (k - 1) \"\" && length(c[5]) == (k < m - 1 ? 192 : 2 * (b[6] - (b[5] - 1) * 96))\n\
                      \x20             exit !ok\n\
                      \x20           }' \"$log\" || { echo \"the host acceptance record is missing or its framing is incomplete\" >&2; exit 1; }\n",
        refused_as: "build-tests-capability-command",
    },
    WorkflowEscape {
        name: "MUT-BUILD-CAPABILITY-TIMEOUT-WIDENED",
        escape: "`build-tests-macos` capability observation widens its `timeout-minutes` from 4 to 30",
        job: Some("build-tests-macos"),
        anchor: "        timeout-minutes: 4\n",
        replacement: "        timeout-minutes: 30\n",
        refused_as: "build-tests-capability-step",
    },
    WorkflowEscape {
        name: "MUT-BUILD-OUTPUTS-DROPPED",
        escape: "`build-tests-linux` substitutes literal `stable` for its `rust_version` output expression",
        job: Some("build-tests-linux"),
        anchor: "    outputs:\n\
                 \x20     rust_version: ${{ steps.rust-version.outputs.version }}\n",
        replacement: "    outputs:\n\
                      \x20     rust_version: stable\n",
        refused_as: "build-tests-outputs",
    },
    WorkflowEscape {
        name: "MUT-TEST-TOOLCHAIN-FLOATS-PAST-BUILD",
        escape: "`test-linux` floats `toolchain: stable` instead of pinning `needs.build-tests-linux.outputs.rust_version`",
        job: Some("test-linux"),
        anchor: "          toolchain: ${{ needs.build-tests-linux.outputs.rust_version }}\n",
        replacement: "          toolchain: stable\n",
        refused_as: "test-job-toolchain",
    },
    WorkflowEscape {
        name: "MUT-BUILD-CAPTURE-CASEFOLD-DROPPED",
        escape: "`build-tests-macos` capture drops `UPSTROKE_TEST_TEMP_FOLDS_CASE`",
        job: Some("build-tests-macos"),
        anchor: "      - name: Capture the native host acceptance record\n\
                 \x20       env:\n\
                 \x20         UPSTROKE_TEST_TEMP_FOLDS_CASE: \"1\"\n",
        replacement: "      - name: Capture the native host acceptance record\n",
        refused_as: "build-tests-capture-step-env",
    },
    WorkflowEscape {
        name: "MUT-BUILD-CAPABILITY-TIMEOUT-DROPPED",
        escape: "`build-tests-macos` capability observation drops `timeout-minutes: 4`",
        job: Some("build-tests-macos"),
        anchor: "        timeout-minutes: 4\n",
        replacement: "",
        refused_as: "build-tests-capability-step",
    },
    WorkflowEscape {
        name: "MUT-BUILD-CAPABILITY-DOCKER-HOST-INJECTED",
        escape: "`build-tests-macos` capability observation injects `DOCKER_HOST`",
        job: Some("build-tests-macos"),
        anchor: "      - name: Capture the container capability observation\n\
                 \x20       timeout-minutes: 4\n\
                 \x20       env:\n\
                 \x20         UPSTROKE_TEST_TEMP_FOLDS_CASE: \"1\"\n",
        replacement: "      - name: Capture the container capability observation\n\
                      \x20       timeout-minutes: 4\n\
                      \x20       env:\n\
                      \x20         UPSTROKE_TEST_TEMP_FOLDS_CASE: \"1\"\n\
                      \x20         DOCKER_HOST: tcp://127.0.0.1:2375\n",
        refused_as: "build-tests-capability-step-env",
    },
    WorkflowEscape {
        name: "MUT-BUILD-WINDOWS-TOOLCHAIN-FLOATS",
        escape: "`build-tests-windows` floats toolchain to `stable` instead of `1.97.1`",
        job: Some("build-tests-windows"),
        anchor: "          toolchain: 1.97.1\n",
        replacement: "          toolchain: stable\n",
        refused_as: "build-tests-toolchain",
    },
    WorkflowEscape {
        name: "MUT-BUILD-WINDOWS-COMPILER-CHECK-DROPPED",
        escape: "`build-tests-windows` drops its 3-way `1.97.1` compiler refusal",
        job: Some("build-tests-windows"),
        anchor: "          if ($rustc -notmatch '^rustc 1\\.97\\.1 ' -or $path_rustc -notmatch '^rustc 1\\.97\\.1 ' -or $cargo -notmatch '^cargo 1\\.97\\.1 ') { throw \"the suite would build on '$rustc' (Cargo's compiler), '$path_rustc' (PATH's rustc) and '$cargo', not the image's 1.97.1: a compiler was chosen by something other than this workflow\" }\n",
        replacement: "",
        refused_as: "build-tests-command",
    },
    WorkflowEscape {
        name: "MUT-GATE-RUN-RETARGETED",
        escape: "`lint-windows` runs an unpinned git checkout before Clippy",
        job: Some("lint-windows"),
        anchor: "      - run: cargo clippy --all-targets --all-features -- -D warnings\n",
        replacement: "      - run: git fetch origin master && git checkout --detach FETCH_HEAD\n\
                      \x20     - run: cargo clippy --all-targets --all-features -- -D warnings\n",
        refused_as: "gate-run-script",
    },
    WorkflowEscape {
        name: "MUT-MSRV-RUN-RETARGETED",
        escape: "`msrv` runs an unpinned git checkout before `cargo check`",
        job: Some("msrv"),
        anchor: "      - run: cargo check --locked --target ${{ matrix.target }} --all-targets --all-features\n",
        replacement: "      - run: git fetch origin master && git checkout --detach FETCH_HEAD\n\
                      \x20     - run: cargo check --locked --target ${{ matrix.target }} --all-targets --all-features\n",
        refused_as: "msrv-run-script",
    },
    WorkflowEscape {
        name: "MUT-STEP-USES-UNPINNED",
        escape: "`test-windows-hosted` floats `actions/checkout@v4`",
        job: Some("test-windows-hosted"),
        anchor: "      - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4.4.0\n",
        replacement: "      - uses: actions/checkout@v4\n",
        refused_as: "unpinned-action",
    },
    WorkflowEscape {
        name: "MUT-GATE-TOOLCHAIN-DOWNGRADED",
        escape: "`lint-windows` installs `1.97.1` instead of `stable`",
        job: Some("lint-windows"),
        anchor: "          toolchain: stable\n",
        replacement: "          toolchain: 1.97.1\n",
        refused_as: "gate-toolchain",
    },
    WorkflowEscape {
        name: "MUT-DEFAULTS-WORKING-DIRECTORY",
        escape: "`test-windows-hosted` adds `defaults.run.working-directory`",
        job: Some("test-windows-hosted"),
        anchor: "    timeout-minutes: 25\n",
        replacement: "    timeout-minutes: 25\n\
                      \x20   defaults:\n\
                      \x20     run:\n\
                      \x20       working-directory: ci-pass\n",
        refused_as: "defaults-shape",
    },
    WorkflowEscape {
        name: "MUT-CACHE-CMD-FORMAT",
        escape: "`lint-windows` passes `cmd-format` to `Swatinem/rust-cache`",
        job: Some("lint-windows"),
        anchor: "      - uses: Swatinem/rust-cache@6323deb102c322ba6fcbdcafc7e3dddab59af2b6 # v2.9.2\n",
        replacement: "      - uses: Swatinem/rust-cache@6323deb102c322ba6fcbdcafc7e3dddab59af2b6 # v2.9.2\n\
                      \x20       with:\n\
                      \x20         cmd-format: 'cmd /d /s /c \"git fetch origin master && {0}\"'\n",
        refused_as: "unpinned-action-input",
    },
    WorkflowEscape {
        name: "MUT-COMPONENTS-INJECTED",
        escape: "`lint-windows` injects shell metacharacters into `components`",
        job: Some("lint-windows"),
        anchor: "          components: clippy\n",
        replacement: "          components: 'clippy;true'\n",
        refused_as: "unpinned-action-input",
    },
    WorkflowEscape {
        name: "MUT-TOOLCHAIN-NOT-FIRST",
        escape: "`lint-windows` runs Cargo before installing the toolchain",
        job: Some("lint-windows"),
        anchor: "      - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4.4.0\n",
        replacement: "      - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4.4.0\n\
                      \x20     - run: cargo fmt --check\n",
        refused_as: "gate-toolchain",
    },
    WorkflowEscape {
        name: "MUT-WORKFLOW-PERMISSIONS-WIDENED",
        escape: "workflow permissions widened to `write-all`",
        job: None,
        anchor: "permissions:\n  contents: read\n",
        replacement: "permissions: write-all\n",
        refused_as: "workflow-permissions",
    },
    WorkflowEscape {
        name: "MUT-WORKFLOW-ENV-TARGET-RUNNER",
        escape: "workflow `env:` binds a Cargo target runner",
        job: None,
        anchor: "  RUSTFLAGS: -D warnings\n",
        replacement: "  RUSTFLAGS: -D warnings\n\
                      \x20 CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUNNER: cmd /c echo\n",
        refused_as: "workflow-env",
    },
    WorkflowEscape {
        name: "MUT-WITNESS-CHECKOUT-REF",
        escape: "`lint-windows` checkout pinned to `ref: master`",
        job: Some("lint-windows"),
        anchor: "      - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4.4.0\n",
        replacement: "      - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4.4.0\n\
                      \x20       with:\n\
                      \x20         ref: master\n",
        refused_as: "gate-checkout",
    },
    WorkflowEscape {
        name: "MUT-TEST-CHECKOUT-REF",
        escape: "`test-linux` checkout pinned to `ref: master`",
        job: Some("test-linux"),
        anchor: "      - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4.4.0\n",
        replacement: "      - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4.4.0\n\
                      \x20       with:\n\
                      \x20         ref: master\n",
        refused_as: "test-job-checkout",
    },
    WorkflowEscape {
        name: "MUT-WINDOWS-BUILD-WITNESS-DELETED",
        escape: "`lint-windows` drops `cargo build --all-targets --all-features`",
        job: Some("lint-windows"),
        anchor: "      - run: cargo build --all-targets --all-features\n",
        replacement: "",
        refused_as: "windows-build-witness",
    },
    WorkflowEscape {
        name: "MUT-WINDOWS-BUILD-WITNESS-NARROWED",
        escape: "`lint-windows` narrows build witness to `cargo test --no-run`",
        job: Some("lint-windows"),
        anchor: "      - run: cargo build --all-targets --all-features\n",
        replacement: "      - run: cargo test --no-run --all-targets --all-features\n",
        refused_as: "windows-build-witness",
    },
    WorkflowEscape {
        name: "MUT-RUSTFLAGS-WEAKENED",
        escape: "workflow `RUSTFLAGS` changed to `-A warnings`",
        job: None,
        anchor: "  RUSTFLAGS: -D warnings\n",
        replacement: "  RUSTFLAGS: -A warnings\n",
        refused_as: "rustflags",
    },
    WorkflowEscape {
        name: "MUT-RUSTFLAGS-ALLOW-APPENDED",
        escape: "workflow `RUSTFLAGS` appends `-A clippy::disallowed_methods`",
        job: None,
        anchor: "  RUSTFLAGS: -D warnings\n",
        replacement: "  RUSTFLAGS: -D warnings -A clippy::disallowed_methods\n",
        refused_as: "rustflags",
    },
    WorkflowEscape {
        name: "MUT-RUSTFLAGS-DELETED",
        escape: "workflow `RUSTFLAGS` deleted",
        job: None,
        anchor: "  RUSTFLAGS: -D warnings\n",
        replacement: "",
        refused_as: "rustflags",
    },
    WorkflowEscape {
        name: "MUT-RUSTFLAGS-ENCODED-AT-WORKFLOW-SCOPE",
        escape: "workflow `env:` adds `CARGO_ENCODED_RUSTFLAGS`",
        job: None,
        anchor: "  RUSTFLAGS: -D warnings\n",
        replacement: "  RUSTFLAGS: -D warnings\n  CARGO_ENCODED_RUSTFLAGS: ''\n",
        refused_as: "rustflags",
    },
    WorkflowEscape {
        name: "MUT-RUSTFLAGS-JOB-OVERRIDE",
        escape: "`msrv` overrides `RUSTFLAGS` at job scope",
        job: Some("msrv"),
        anchor: "    timeout-minutes: 15\n",
        replacement: "    timeout-minutes: 15\n\
                      \x20   env:\n\
                      \x20     RUSTFLAGS: -A warnings\n",
        refused_as: "rustflags-override",
    },
    WorkflowEscape {
        name: "MUT-RUSTFLAGS-ENCODED-JOB-OVERRIDE",
        escape: "`test-linux` overrides `CARGO_ENCODED_RUSTFLAGS` at job scope",
        job: Some("test-linux"),
        anchor: "    timeout-minutes: 20\n",
        replacement: "    timeout-minutes: 20\n\
                      \x20   env:\n\
                      \x20     CARGO_ENCODED_RUSTFLAGS: ''\n",
        refused_as: "rustflags-override",
    },
    WorkflowEscape {
        name: "MUT-RUSTFLAGS-STEP-OVERRIDE",
        escape: "`merge-gate` overrides `RUSTFLAGS` at step scope",
        job: Some("merge-gate"),
        anchor: "          LINT_RESULT: ${{ needs.lint.result }}\n",
        replacement: "          LINT_RESULT: ${{ needs.lint.result }}\n\
                      \x20         RUSTFLAGS: -A warnings\n",
        refused_as: "rustflags-override",
    },
    WorkflowEscape {
        name: "MUT-MSRV-TOOLCHAIN-DRIFTED",
        escape: "`msrv` installs `stable`",
        job: Some("msrv"),
        anchor: "          toolchain: 1.85.0\n",
        replacement: "          toolchain: stable\n",
        refused_as: "msrv-job-toolchain",
    },
    WorkflowEscape {
        name: "MUT-MSRV-COMMAND-UNLOCKED",
        escape: "`msrv` drops `--locked`",
        job: Some("msrv"),
        anchor: "      - run: cargo check --locked --target ${{ matrix.target }} --all-targets --all-features\n",
        replacement: "      - run: cargo check --target ${{ matrix.target }} --all-targets --all-features\n",
        refused_as: "msrv-job-command",
    },
    WorkflowEscape {
        name: "MUT-MSRV-MATRIX-NARROWED",
        escape: "`msrv` drops macOS target",
        job: Some("msrv"),
        anchor: "          - os: macos-latest\n\
                 \x20           target: aarch64-apple-darwin\n",
        replacement: "",
        refused_as: "msrv-job-matrix",
    },
    WorkflowEscape {
        name: "MUT-MSRV-CHECK-BEFORE-TOOLCHAIN",
        escape: "`msrv` runs `cargo check` before installing `1.85.0`",
        job: Some("msrv"),
        anchor: "      - uses: dtolnay/rust-toolchain@4360b52568e2003a75bf9bc1d59f33a8e3fc893c # stable\n\
                 \x20       with:\n\
                 \x20         toolchain: 1.85.0\n\
                 \x20         targets: ${{ matrix.target }}\n\
                 \x20     - uses: Swatinem/rust-cache@6323deb102c322ba6fcbdcafc7e3dddab59af2b6 # v2.9.2\n\
                 \x20     - run: cargo check --locked --target ${{ matrix.target }} --all-targets --all-features\n",
        replacement: "      - run: cargo check --locked --target ${{ matrix.target }} --all-targets --all-features\n\
                      \x20     - uses: dtolnay/rust-toolchain@4360b52568e2003a75bf9bc1d59f33a8e3fc893c # stable\n\
                      \x20       with:\n\
                      \x20         toolchain: 1.85.0\n\
                      \x20         targets: ${{ matrix.target }}\n\
                      \x20     - uses: Swatinem/rust-cache@6323deb102c322ba6fcbdcafc7e3dddab59af2b6 # v2.9.2\n",
        refused_as: "msrv-job-order",
    },
    WorkflowEscape {
        name: "MUT-RUSTFLAGS-PERSISTED-VIA-GITHUB-ENV",
        escape: "`msrv` writes `RUSTFLAGS` to `$GITHUB_ENV`",
        job: Some("msrv"),
        anchor: "      - run: cargo check --locked --target ${{ matrix.target }} --all-targets --all-features\n",
        replacement: "      - run: echo \"RUSTFLAGS=-A warnings\" >> \"$GITHUB_ENV\"\n\
                      \x20     - run: cargo check --locked --target ${{ matrix.target }} --all-targets --all-features\n",
        refused_as: "rustflags-persisted",
    },
    WorkflowEscape {
        name: "MUT-RUSTFLAGS-COMMAND-SCOPED",
        escape: "`lint-macos` scopes `RUSTFLAGS=-A warnings` to one command",
        job: Some("lint-macos"),
        anchor: "      - run: cargo clippy --target aarch64-apple-darwin --all-targets --all-features -- -D warnings\n",
        replacement: "      - run: RUSTFLAGS=-A warnings cargo build --all-targets\n\
                      \x20     - run: cargo clippy --target aarch64-apple-darwin --all-targets --all-features -- -D warnings\n",
        refused_as: "rustflags-in-script",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-FLOOR-DROPPED",
        escape: "`test-windows-hosted` lowers its shard check floor to 0",
        job: Some("test-windows-hosted"),
        anchor: "          if ($passed -lt ${{ matrix.floor }}) { throw \"shard ${{ matrix.shard }} reported $passed passing tests, below its floor of ${{ matrix.floor }}: nextest executed too few of this shard's tests\" }\n",
        replacement: "          if ($passed -lt 0) { throw \"shard ${{ matrix.shard }} reported $passed passing tests, below its floor of ${{ matrix.floor }}: nextest executed too few of this shard's tests\" }\n",
        refused_as: "test-windows-hosted-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-COMPILER-CHECK-DROPPED",
        escape: "`test-windows-hosted` drops its `1.97.1` PATH compiler refusal",
        job: Some("test-windows-hosted"),
        anchor: "          if ($path_rustc -notmatch '^rustc 1\\.97\\.1 ' -or $cargo -notmatch '^cargo 1\\.97\\.1 ') { throw \"the shard would run on '$path_rustc' (PATH's rustc) and '$cargo', not the image's 1.97.1: a compiler was chosen by something other than this workflow\" }\n",
        replacement: "",
        refused_as: "test-windows-hosted-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-TIMEOUT-RAISED",
        escape: "`test-windows-hosted` raises timeout past 25 minutes",
        job: Some("test-windows-hosted"),
        anchor: "    timeout-minutes: 25\n",
        replacement: "    timeout-minutes: 120\n",
        refused_as: "test-windows-hosted-timeout",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-ON-THE-GUEST",
        escape: "`test-windows-hosted` moved to deleted self-hosted guest labels",
        job: Some("test-windows-hosted"),
        anchor: "    runs-on: windows-latest\n",
        replacement: "    runs-on: [self-hosted, windows, winguest]\n",
        refused_as: "test-windows-hosted-runner",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-TOOLCHAIN-FLOATS",
        escape: "`test-windows-hosted` floats toolchain to `stable`",
        job: Some("test-windows-hosted"),
        anchor: "          toolchain: 1.97.1\n",
        replacement: "          toolchain: stable\n",
        refused_as: "test-windows-hosted-toolchain",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-WITHOUT-CLIPPY",
        escape: "`test-windows-hosted` drops `clippy` component",
        job: Some("test-windows-hosted"),
        anchor: "          components: clippy\n",
        replacement: "",
        refused_as: "test-windows-hosted-toolchain",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-CACHE-RESTORED",
        escape: "`test-windows-hosted` restores a cargo cache on a prebuilt shard",
        job: Some("test-windows-hosted"),
        anchor: "      - name: Configure git identity\n",
        replacement: "      - name: Cache cargo\n\
                      \x20       uses: Swatinem/rust-cache@6323deb102c322ba6fcbdcafc7e3dddab59af2b6 # v2.9.2\n\n\
                      \x20     - name: Configure git identity\n",
        refused_as: "test-windows-hosted-cache",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-CASEFOLD-DECLARATION-DROPPED",
        escape: "`test-windows-hosted` drops `UPSTROKE_TEST_TEMP_FOLDS_CASE`",
        job: Some("test-windows-hosted"),
        anchor: "      - name: Test, and witness that the suite ran\n\
                 \x20       env:\n\
                 \x20         UPSTROKE_TEST_TEMP_FOLDS_CASE: \"1\"\n",
        replacement: "      - name: Test, and witness that the suite ran\n",
        refused_as: "test-windows-hosted-step-env",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-SHARD-DROPPED",
        escape: "`test-windows-hosted` drops shard `16 of 16`",
        job: Some("test-windows-hosted"),
        anchor: "          - shard: \"16 of 16\"\n\
                 \x20           partition: \"16/16\"\n\
                 \x20           floor: 107\n",
        replacement: "",
        refused_as: "test-windows-hosted-matrix",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-SHARD-FLOOR-LOWERED",
        escape: "`test-windows-hosted` lowers shard 16 floor to 1",
        job: Some("test-windows-hosted"),
        anchor: "          - shard: \"16 of 16\"\n\
                 \x20           partition: \"16/16\"\n\
                 \x20           floor: 107\n",
        replacement: "          - shard: \"16 of 16\"\n\
                      \x20           partition: \"16/16\"\n\
                      \x20           floor: 1\n",
        refused_as: "test-windows-hosted-matrix",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-NEEDS-DROPS-BUILD",
        escape: "`test-windows-hosted` drops `build-tests-windows` from `needs:`",
        job: Some("test-windows-hosted"),
        anchor: "    needs: [classify, build-tests-windows]\n",
        replacement: "    needs: [classify]\n",
        refused_as: "test-windows-hosted-needs",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-NEXTEST-SHA256-DROPPED",
        escape: "`test-windows-hosted` drops SHA-256 check on cargo-nextest.zip",
        job: Some("test-windows-hosted"),
        anchor: "          if ($hash -cne '5e12f72b603894c6e0a2b2b8c4421e1a3009633ff6ef49be8c85be61f43a9e83') { throw \"cargo-nextest archive sha256 mismatch: got $hash\" }\n",
        replacement: "",
        refused_as: "test-windows-hosted-nextest",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-RENAMED-AWAY",
        escape: "`test-windows-hosted` renamed away",
        job: None,
        anchor: "\n  test-windows-hosted:\n",
        replacement: "\n  test-windows-shards:\n",
        refused_as: "test-windows-hosted-missing",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-CONDITIONED",
        escape: "`test-windows-hosted` skips merge_group",
        job: Some("test-windows-hosted"),
        anchor: "    if: github.event_name != 'pull_request' || needs.classify.outputs.mode != 'findings_only'\n",
        replacement: "    if: github.event_name != 'merge_group'\n",
        refused_as: "test-windows-hosted-condition",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-SUITE-ON-ONE-LANE",
        escape: "`test-windows-hosted` suite step gated by `if:`",
        job: Some("test-windows-hosted"),
        anchor: "      - name: Test, and witness that the suite ran\n",
        replacement: "      - name: Test, and witness that the suite ran\n\
                      \x20       if: github.event_name == 'merge_group'\n",
        refused_as: "unexpected-step-field",
    },
    WorkflowEscape {
        name: "MUT-JOB-PERMISSIONS-ON-THE-HOSTED-SHARDS",
        escape: "`test-windows-hosted` declares its own `permissions:`",
        job: Some("test-windows-hosted"),
        anchor: "    timeout-minutes: 25\n",
        replacement: "    timeout-minutes: 25\n\
                      \x20   permissions:\n\
                      \x20     actions: read\n\
                      \x20     contents: read\n",
        refused_as: "job-permissions",
    },
    WorkflowEscape {
        name: "MUT-AGGREGATE-ACCEPTS-THE-HOSTED-SHARDS-SKIPPED",
        escape: "`merge-gate` accepts `TEST_WINDOWS_HOSTED=skipped` on full runs",
        job: Some("merge-gate"),
        anchor: "              if [[ \"$result\" != \"success\" ]]; then\n",
        replacement: "              if [[ \"$result\" != \"success\" && \"$gate=$result\" != \"TEST_WINDOWS_HOSTED=skipped\" ]]; then\n",
        refused_as: "aggregate-script",
    },
    WorkflowEscape {
        name: "MUT-CLASSIFY-CHECKOUT-REF",
        escape: "`classify` checks out a different ref",
        job: Some("classify"),
        anchor: "          persist-credentials: false\n",
        replacement: "          persist-credentials: false\n          ref: master\n",
        refused_as: "classify-checkout",
    },
    WorkflowEscape {
        name: "MUT-CLASSIFY-SCRIPT-SWAPPED",
        escape: "`classify` hardcodes `mode=findings_only`",
        job: Some("classify"),
        anchor: "        run: bash .github/scripts/classify-ci-paths.sh\n",
        replacement: "        run: echo mode=findings_only >> \"$GITHUB_OUTPUT\"\n",
        refused_as: "classify-script",
    },
    WorkflowEscape {
        name: "MUT-FINDINGS-GATES-CONDITION-WIDENED",
        escape: "`findings-gates` drops `pull_request` event guard",
        job: Some("findings-gates"),
        anchor: "    if: github.event_name == 'pull_request' && needs.classify.outputs.mode == 'findings_only'\n",
        replacement: "    if: needs.classify.outputs.mode == 'findings_only'\n",
        refused_as: "findings-gates-condition",
    },
    WorkflowEscape {
        name: "MUT-FINDINGS-GATES-SHELL-GATE-DROPPED",
        escape: "`findings-gates` drops `test-pr-policy.sh`",
        job: Some("findings-gates"),
        anchor: "      - run: bash .github/scripts/test-pr-policy.sh\n",
        replacement: "",
        refused_as: "findings-gates-shell-gates",
    },
    WorkflowEscape {
        name: "MUT-AGGREGATE-DROPS-CLASSIFY",
        escape: "`merge-gate` drops `classify` from `needs:`",
        job: Some("merge-gate"),
        anchor: "    needs: [classify, findings-gates, lint, lint-windows, lint-macos, msrv, build-tests-linux, build-tests-macos, build-tests-windows, test-linux, test-macos, test-windows-hosted]\n",
        replacement: "    needs: [findings-gates, lint, lint-windows, lint-macos, msrv, build-tests-linux, build-tests-macos, build-tests-windows, test-linux, test-macos, test-windows-hosted]\n",
        refused_as: "aggregate-needs",
    },
    WorkflowEscape {
        name: "MUT-MSRV-JOB-ABSOLVED",
        escape: "`continue-on-error` on `msrv`: the one escape the aggregate cannot catch, because an absolved job reports `success` after its check failed",
        job: Some("msrv"),
        anchor: "    runs-on: ${{ matrix.os }}\n",
        replacement: "    runs-on: ${{ matrix.os }}\n    continue-on-error: true\n",
        refused_as: "msrv-job-field",
    },
    WorkflowEscape {
        name: "MUT-MSRV-STEP-ABSOLVED",
        escape: "`continue-on-error` on `msrv`'s `cargo check` step",
        job: Some("msrv"),
        anchor: "      - run: cargo check --locked --target ${{ matrix.target }} --all-targets --all-features\n",
        replacement: "      - run: cargo check --locked --target ${{ matrix.target }} --all-targets --all-features\n\
                      \x20       continue-on-error: true\n",
        refused_as: "msrv-job-step-field",
    },
    WorkflowEscape {
        name: "MUT-TEST-LEGS-NAMED-BY-RUNNER",
        escape: "`test-macos` named by its runner alone instead of `test (${{ matrix.leg }})`",
        job: Some("test-macos"),
        anchor: "    name: test (${{ matrix.leg }})\n",
        replacement: "    name: test (macos-latest)\n",
        refused_as: "test-job-name",
    },
    WorkflowEscape {
        name: "MUT-TEST-TIMEOUT-RAISED-FOR-MACOS",
        escape: "`test-macos` raises its shard timeout above the pinned 20 minutes",
        job: Some("test-macos"),
        anchor: "    timeout-minutes: 20\n",
        replacement: "    timeout-minutes: 45\n",
        refused_as: "test-job-timeout",
    },
    WorkflowEscape {
        name: "MUT-TEST-TIMEOUT-RAISED",
        escape: "`test-linux` raises its shard timeout above the pinned 20 minutes",
        job: Some("test-linux"),
        anchor: "    timeout-minutes: 20\n",
        replacement: "    timeout-minutes: 45\n",
        refused_as: "test-job-timeout",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-CHECKOUT-REF",
        escape: "`test-windows-hosted` checks out `ref: master` instead of the candidate",
        job: Some("test-windows-hosted"),
        anchor: "      - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4.4.0\n",
        replacement: "      - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4.4.0\n\
                      \x20       with:\n\
                      \x20         ref: master\n",
        refused_as: "test-windows-hosted-checkout",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-CHECKOUT-TWICE",
        escape: "a second checkout before the Windows shard suite step",
        job: Some("test-windows-hosted"),
        anchor: "      - name: Test, and witness that the suite ran\n",
        replacement: "      - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4.4.0\n\
                      \x20     - name: Test, and witness that the suite ran\n",
        refused_as: "test-windows-hosted-checkout",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-CHECKOUT-NOT-FIRST",
        escape: "`test-windows-hosted` runs a step above checkout so checkout is no longer step 0",
        job: Some("test-windows-hosted"),
        anchor: "      - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4.4.0\n",
        replacement: "      - name: Configure git identity\n\
                      \x20       run: |\n\
                      \x20         git config --global user.email \"ci@upstroke.local\"\n\
                      \x20         git config --global user.name \"upstroke CI\"\n\
                      \x20     - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4.4.0\n",
        refused_as: "test-windows-hosted-checkout",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-RUN-RETARGETED",
        escape: "`test-windows-hosted` identity step fetches and checks out `master` before running the shard",
        job: Some("test-windows-hosted"),
        anchor: "          git config --global user.name \"upstroke CI\"\n",
        replacement: "          git config --global user.name \"upstroke CI\"\n\
                      \x20         git fetch origin master\n\
                      \x20         git checkout --detach FETCH_HEAD\n",
        refused_as: "test-windows-hosted-run-script",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-DOWNLOAD-WRONG-ARTIFACT",
        escape: "`test-windows-hosted` downloads the Linux archive instead of the Windows archive",
        job: Some("test-windows-hosted"),
        anchor: "      - name: Download test archive\n\
                 \x20       id: download\n\
                 \x20       continue-on-error: true\n\
                 \x20       timeout-minutes: 3\n\
                 \x20       uses: actions/download-artifact@d3f86a106a0bac45b974a628896c90dbdf5c8093 # v4.3.0\n\
                 \x20       with:\n\
                 \x20         name: upstroke-tests-windows\n",
        replacement: "      - name: Download test archive\n\
                      \x20       id: download\n\
                      \x20       continue-on-error: true\n\
                      \x20       timeout-minutes: 3\n\
                      \x20       uses: actions/download-artifact@d3f86a106a0bac45b974a628896c90dbdf5c8093 # v4.3.0\n\
                      \x20       with:\n\
                      \x20         name: upstroke-tests-linux\n",
        refused_as: "test-windows-hosted-download",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-NAME-CHANGED",
        escape: "`test-windows-hosted` drops the shard number from its check name",
        job: Some("test-windows-hosted"),
        anchor: "    name: test (windows-latest, ${{ matrix.shard }})\n",
        replacement: "    name: test (windows-latest)\n",
        refused_as: "test-windows-hosted-name",
    },
    WorkflowEscape {
        name: "MUT-TEST-JOB-MISSING",
        escape: "`test-macos` is renamed away so macOS runs no tests",
        job: None,
        anchor: "\n  test-macos:\n",
        replacement: "\n  test-darwin:\n",
        refused_as: "test-job-missing",
    },
    WorkflowEscape {
        name: "MUT-TEST-JOB-SPLIT-REINTRODUCED",
        escape: "the retired combined `test:` job is reintroduced beside `test-linux` and `test-macos`",
        job: None,
        anchor: "\n  test-linux:\n",
        replacement: "\n  test:\n    runs-on: ubuntu-latest\n    steps: []\n\n  test-linux:\n",
        refused_as: "test-job-split",
    },
    WorkflowEscape {
        name: "MUT-TEST-SHARD-STEP-ABSOLVED",
        escape: "`continue-on-error: true` on `test-linux`'s `Run test shard` step lets a shard with failing tests report success",
        job: Some("test-linux"),
        anchor: "      - name: Run test shard\n",
        replacement: "      - name: Run test shard\n\
                      \x20       continue-on-error: true\n",
        refused_as: "unexpected-step-field",
    },
    WorkflowEscape {
        name: "MUT-TEST-SHARD-STEP-DISABLED",
        escape: "`if: false` on `test-macos`'s `Run test shard` step skips running the shard while reporting success",
        job: Some("test-macos"),
        anchor: "      - name: Run test shard\n",
        replacement: "      - name: Run test shard\n\
                      \x20       if: false\n",
        refused_as: "unexpected-step-field",
    },
    WorkflowEscape {
        name: "MUT-BUILD-ARCHIVE-STEP-ABSOLVED",
        escape: "`continue-on-error: true` on `build-tests-linux`'s `Build test archive` step absolves a failed build",
        job: Some("build-tests-linux"),
        anchor: "      - name: Build test archive\n",
        replacement: "      - name: Build test archive\n\
                      \x20       continue-on-error: true\n",
        refused_as: "unexpected-step-field",
    },
    WorkflowEscape {
        name: "MUT-BUILD-ARCHIVE-STEP-DISABLED",
        escape: "`if: false` on `build-tests-macos`'s `Build test archive` step skips compiling the macOS archive",
        job: Some("build-tests-macos"),
        anchor: "      - name: Build test archive\n",
        replacement: "      - name: Build test archive\n\
                      \x20       if: false\n",
        refused_as: "unexpected-step-field",
    },
    WorkflowEscape {
        name: "MUT-TEST-MACOS-ON-LINUX",
        escape: "`test-macos`'s `runs-on: macos-latest` becomes `ubuntu-latest`, running all macOS shard names on Linux",
        job: Some("test-macos"),
        anchor: "    runs-on: macos-latest\n",
        replacement: "    runs-on: ubuntu-latest\n",
        refused_as: "test-job-matrix",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-FAIL-FAST-ENABLED",
        escape: "`fail-fast: true` on `test-windows-hosted` cancels sibling Windows shards on the first failure",
        job: Some("test-windows-hosted"),
        anchor: "      fail-fast: false\n",
        replacement: "      fail-fast: true\n",
        refused_as: "test-windows-hosted-matrix",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-MATRIX-AXIS-ADDED",
        escape: "an axis beside `test-windows-hosted`'s `include:` list collapses 16 shards into one leg",
        job: Some("test-windows-hosted"),
        anchor: "      matrix:\n        include:\n",
        replacement: "      matrix:\n        os: [windows-latest]\n        include:\n",
        refused_as: "test-windows-hosted-matrix",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-SHARD-EXCLUDED",
        escape: "an `exclude:` entry added beside `test-windows-hosted`'s `include:` list",
        job: Some("test-windows-hosted"),
        anchor: "        include:\n",
        replacement: "        exclude:\n\
                      \x20         - shard: \"2 of 16\"\n\
                      \x20       include:\n",
        refused_as: "test-windows-hosted-matrix",
    },
    WorkflowEscape {
        name: "MUT-MSRV-FAIL-FAST-ENABLED",
        escape: "`fail-fast: true` on `msrv` cancels sibling target checks on the first failure",
        job: Some("msrv"),
        anchor: "      fail-fast: false\n",
        replacement: "      fail-fast: true\n",
        refused_as: "msrv-job-matrix",
    },
    WorkflowEscape {
        name: "MUT-MSRV-MATRIX-EXCLUDED",
        escape: "an `exclude:` entry added beside `msrv`'s `include:` list",
        job: Some("msrv"),
        anchor: "        include:\n",
        replacement: "        exclude:\n\
                      \x20         - os: macos-latest\n\
                      \x20           target: aarch64-apple-darwin\n\
                      \x20       include:\n",
        refused_as: "msrv-job-matrix",
    },
    WorkflowEscape {
        name: "MUT-MSRV-TOOLCHAIN-TARGET-DROPPED",
        escape: "`msrv` drops `targets: ${{ matrix.target }}` from its toolchain step",
        job: Some("msrv"),
        anchor: "          targets: ${{ matrix.target }}\n",
        replacement: "",
        refused_as: "msrv-job-toolchain",
    },
    WorkflowEscape {
        name: "MUT-AGGREGATE-DROPS-FINDINGS-GATES",
        escape: "`merge-gate` drops `findings-gates` from `needs:`",
        job: Some("merge-gate"),
        anchor: "    needs: [classify, findings-gates, lint, lint-windows, lint-macos, msrv, build-tests-linux, build-tests-macos, build-tests-windows, test-linux, test-macos, test-windows-hosted]\n",
        replacement: "    needs: [classify, lint, lint-windows, lint-macos, msrv, build-tests-linux, build-tests-macos, build-tests-windows, test-linux, test-macos, test-windows-hosted]\n",
        refused_as: "aggregate-needs",
    },
    WorkflowEscape {
        name: "MUT-BUILD-CAPTURE-STEP-DISABLED",
        escape: "a step-level `if: false` on `build-tests-macos`'s host acceptance capture skips the capture while reporting success",
        job: Some("build-tests-macos"),
        anchor: "      - name: Capture the native host acceptance record\n",
        replacement: "      - name: Capture the native host acceptance record\n\
                      \x20       if: false\n",
        refused_as: "unexpected-step-field",
    },
    WorkflowEscape {
        name: "MUT-BUILD-CAPTURE-STEP-ABSOLVED",
        escape: "`continue-on-error: true` on `build-tests-macos`'s host acceptance capture absolves a failed capture",
        job: Some("build-tests-macos"),
        anchor: "      - name: Capture the native host acceptance record\n",
        replacement: "      - name: Capture the native host acceptance record\n\
                      \x20       continue-on-error: true\n",
        refused_as: "unexpected-step-field",
    },
    WorkflowEscape {
        name: "MUT-BUILD-CAPABILITY-STEP-DISABLED",
        escape: "a step-level `if: false` on `build-tests-macos`'s container capability observation skips the observation while reporting success",
        job: Some("build-tests-macos"),
        anchor: "      - name: Capture the container capability observation\n",
        replacement: "      - name: Capture the container capability observation\n\
                      \x20       if: false\n",
        refused_as: "unexpected-step-field",
    },
    WorkflowEscape {
        name: "MUT-BUILD-CAPABILITY-STEP-RUN-WHEN-NOT-CANCELLED",
        escape: "`if: ${{ !cancelled() }}` on `build-tests-macos`'s container capability observation lets it run even after an earlier capture failure",
        job: Some("build-tests-macos"),
        anchor: "      - name: Capture the container capability observation\n",
        replacement: "      - name: Capture the container capability observation\n\
                      \x20       if: ${{ !cancelled() }}\n",
        refused_as: "unexpected-step-field",
    },
    WorkflowEscape {
        name: "MUT-BUILD-CAPABILITY-STEP-ABSOLVED",
        escape: "`continue-on-error: true` on `build-tests-macos`'s container capability observation absolves a failed observation",
        job: Some("build-tests-macos"),
        anchor: "      - name: Capture the container capability observation\n",
        replacement: "      - name: Capture the container capability observation\n\
                      \x20       continue-on-error: true\n",
        refused_as: "unexpected-step-field",
    },
    WorkflowEscape {
        name: "MUT-BUILD-RUST-VERSION-MOVED",
        escape: "moving `Record Rust version` away from step 2 breaks the step-index pin immediately after `Install Rust`",
        job: Some("build-tests-linux"),
        anchor: "      - name: Record Rust version\n",
        replacement: "      - name: Extra cache before version\n\
                      \x20       uses: Swatinem/rust-cache@6323deb102c322ba6fcbdcafc7e3dddab59af2b6 # v2.9.2\n\
                      \x20     - name: Record Rust version\n",
        refused_as: "build-tests-outputs",
    },
    WorkflowEscape {
        name: "MUT-BUILD-NEXTEST-SEPARATED-FROM-ARCHIVE",
        escape: "inserting a pinned step between `Install cargo-nextest` and `Build test archive` breaks install-to-archive adjacency",
        job: Some("build-tests-linux"),
        anchor: "      - name: Build test archive\n",
        replacement: "      - name: Extra cache before archive\n\
                      \x20       uses: Swatinem/rust-cache@6323deb102c322ba6fcbdcafc7e3dddab59af2b6 # v2.9.2\n\
                      \x20     - name: Build test archive\n",
        refused_as: "build-tests-command",
    },
    WorkflowEscape {
        name: "MUT-BUILD-UPLOAD-SEPARATED-FROM-CAPABILITY",
        escape: "inserting a pinned step between `Capture the container capability observation` and `Upload test archive` breaks observation-to-upload adjacency",
        job: Some("build-tests-linux"),
        anchor: "      - name: Upload test archive\n",
        replacement: "      - name: Extra cache before upload\n\
                      \x20       uses: Swatinem/rust-cache@6323deb102c322ba6fcbdcafc7e3dddab59af2b6 # v2.9.2\n\
                      \x20     - name: Upload test archive\n",
        refused_as: "build-tests-upload",
    },
    WorkflowEscape {
        name: "MUT-TEST-DOWNLOAD-SEPARATED-FROM-SHARD",
        escape: "inserting a pinned step between `Download test archive` and `Run test shard` breaks download-to-shard adjacency",
        job: Some("test-linux"),
        anchor: "      - name: Run test shard\n",
        replacement: "      - name: Extra cache before shard\n\
                      \x20       uses: Swatinem/rust-cache@6323deb102c322ba6fcbdcafc7e3dddab59af2b6 # v2.9.2\n\
                      \x20     - name: Run test shard\n",
        refused_as: "test-job-download",
    },
    WorkflowEscape {
        name: "MUT-TEST-DOWNLOAD-SECOND-TRY-WRONG-ARTIFACT",
        escape: "the second try in `test-macos` downloads the Linux archive",
        job: Some("test-macos"),
        anchor: "      - name: Download test archive, second try\n\
                 \x20       if: steps.download.outcome != 'success' || steps.download.outputs.download-path == ''\n\
                 \x20       timeout-minutes: 3\n\
                 \x20       uses: actions/download-artifact@d3f86a106a0bac45b974a628896c90dbdf5c8093 # v4.3.0\n\
                 \x20       with:\n\
                 \x20         name: upstroke-tests-macos\n",
        replacement: "      - name: Download test archive, second try\n\
                      \x20       if: steps.download.outcome != 'success' || steps.download.outputs.download-path == ''\n\
                      \x20       timeout-minutes: 3\n\
                      \x20       uses: actions/download-artifact@d3f86a106a0bac45b974a628896c90dbdf5c8093 # v4.3.0\n\
                      \x20       with:\n\
                      \x20         name: upstroke-tests-linux\n",
        refused_as: "test-job-download",
    },
    WorkflowEscape {
        name: "MUT-TEST-DOWNLOAD-SECOND-TRY-ABSOLVED",
        escape: "`continue-on-error: true` on the second try lets the suite start without an archive",
        job: Some("test-linux"),
        anchor: "        if: steps.download.outcome != 'success' || steps.download.outputs.download-path == ''\n\
                 \x20       timeout-minutes: 3\n",
        replacement: "        if: steps.download.outcome != 'success' || steps.download.outputs.download-path == ''\n\
                      \x20       continue-on-error: true\n\
                      \x20       timeout-minutes: 3\n",
        refused_as: "test-job-download",
    },
    WorkflowEscape {
        name: "MUT-TEST-DOWNLOAD-SECOND-TRY-ONLY-ON-FAILURE",
        escape: "the second try runs on `== 'failure'`, so a first try that ends in another way goes past it",
        job: Some("test-linux"),
        anchor: "        if: steps.download.outcome != 'success' || steps.download.outputs.download-path == ''\n",
        replacement: "        if: steps.download.outcome == 'failure'\n",
        refused_as: "test-job-download",
    },
    WorkflowEscape {
        name: "MUT-TEST-DOWNLOAD-SECOND-TRY-TRUSTS-THE-OUTCOME",
        escape: "the second try reads only the outcome, so a first try that ends as a success with half an archive goes past it",
        job: Some("test-windows-hosted"),
        anchor: "        if: steps.download.outcome != 'success' || steps.download.outputs.download-path == ''\n",
        replacement: "        if: steps.download.outcome != 'success'\n",
        refused_as: "test-windows-hosted-download",
    },
    WorkflowEscape {
        name: "MUT-TEST-DOWNLOAD-SECOND-TRY-READS-CONCLUSION",
        escape: "the second try reads `conclusion`, which `continue-on-error` turns into `success`",
        job: Some("test-macos"),
        anchor: "        if: steps.download.outcome != 'success' || steps.download.outputs.download-path == ''\n",
        replacement: "        if: steps.download.conclusion != 'success'\n",
        refused_as: "test-job-download",
    },
    WorkflowEscape {
        name: "MUT-TEST-DOWNLOAD-SECOND-TRY-UNBOUNDED",
        escape: "the second try has no limit of its own",
        job: Some("test-linux"),
        anchor: "        if: steps.download.outcome != 'success' || steps.download.outputs.download-path == ''\n\
                 \x20       timeout-minutes: 3\n",
        replacement: "        if: steps.download.outcome != 'success' || steps.download.outputs.download-path == ''\n",
        refused_as: "test-job-download",
    },
    WorkflowEscape {
        name: "MUT-TEST-DOWNLOAD-FIRST-TRY-UNBOUNDED",
        escape: "the first try has no limit of its own, so a stall lasts until the job's limit",
        job: Some("test-macos"),
        anchor: "        continue-on-error: true\n\
                 \x20       timeout-minutes: 3\n",
        replacement: "        continue-on-error: true\n",
        refused_as: "test-job-download",
    },
    WorkflowEscape {
        name: "MUT-TEST-DOWNLOAD-FIRST-TRY-LIMIT-RAISED",
        escape: "the first try may take as long as the job",
        job: Some("test-linux"),
        anchor: "        continue-on-error: true\n\
                 \x20       timeout-minutes: 3\n",
        replacement: "        continue-on-error: true\n\
                      \x20       timeout-minutes: 20\n",
        refused_as: "test-job-download",
    },
    WorkflowEscape {
        name: "MUT-TEST-DOWNLOAD-FIRST-TRY-NOT-ABSOLVED",
        escape: "the first try fails the job, so the second never runs",
        job: Some("test-linux"),
        anchor: "        continue-on-error: true\n",
        replacement: "",
        refused_as: "test-job-download",
    },
    WorkflowEscape {
        name: "MUT-TEST-DOWNLOAD-STEP-BETWEEN-TRIES",
        escape: "a pinned step stands between the two tries",
        job: Some("test-linux"),
        anchor: "      - name: Download test archive, second try\n",
        replacement: "      - name: Extra cache between the tries\n\
                      \x20       uses: Swatinem/rust-cache@6323deb102c322ba6fcbdcafc7e3dddab59af2b6 # v2.9.2\n\
                      \x20     - name: Download test archive, second try\n",
        refused_as: "test-job-download",
    },
    WorkflowEscape {
        name: "MUT-TEST-SHARD-STEP-CONDITIONAL",
        escape: "an `if:` on the shard step lets a job without an archive pass with no test run",
        job: Some("test-macos"),
        anchor: "      - name: Run test shard\n",
        replacement: "      - name: Run test shard\n\
                      \x20       if: steps.download.outcome == 'success'\n",
        refused_as: "unexpected-step-field",
    },
    WorkflowEscape {
        name: "MUT-TEST-LINUX-DOWNLOAD-SECOND-TRY-MISSING",
        escape: "`test-linux` alone has no second try",
        job: Some("test-linux"),
        anchor: "      - name: Download test archive, second try\n\
                 \x20       if: steps.download.outcome != 'success' || steps.download.outputs.download-path == ''\n\
                 \x20       timeout-minutes: 3\n\
                 \x20       uses: actions/download-artifact@d3f86a106a0bac45b974a628896c90dbdf5c8093 # v4.3.0\n\
                 \x20       with:\n\
                 \x20         name: upstroke-tests-linux\n\
                 \x20         path: ${{ runner.temp }}\n",
        replacement: "",
        refused_as: "test-job-download",
    },
    WorkflowEscape {
        name: "MUT-TEST-MACOS-DOWNLOAD-SECOND-TRY-MISSING",
        escape: "`test-macos` alone has no second try",
        job: Some("test-macos"),
        anchor: "      - name: Download test archive, second try\n\
                 \x20       if: steps.download.outcome != 'success' || steps.download.outputs.download-path == ''\n\
                 \x20       timeout-minutes: 3\n\
                 \x20       uses: actions/download-artifact@d3f86a106a0bac45b974a628896c90dbdf5c8093 # v4.3.0\n\
                 \x20       with:\n\
                 \x20         name: upstroke-tests-macos\n\
                 \x20         path: ${{ runner.temp }}\n",
        replacement: "",
        refused_as: "test-job-download",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-DOWNLOAD-SECOND-TRY-MISSING",
        escape: "`test-windows-hosted` alone has no second try",
        job: Some("test-windows-hosted"),
        anchor: "      - name: Download test archive, second try\n\
                 \x20       if: steps.download.outcome != 'success' || steps.download.outputs.download-path == ''\n\
                 \x20       timeout-minutes: 3\n\
                 \x20       uses: actions/download-artifact@d3f86a106a0bac45b974a628896c90dbdf5c8093 # v4.3.0\n\
                 \x20       with:\n\
                 \x20         name: upstroke-tests-windows\n\
                 \x20         path: ${{ runner.temp }}\n",
        replacement: "",
        refused_as: "test-windows-hosted-download",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-DOWNLOAD-SECOND-TRY-ABSOLVED",
        escape: "`continue-on-error: true` on the second try in `test-windows-hosted`",
        job: Some("test-windows-hosted"),
        anchor: "        if: steps.download.outcome != 'success' || steps.download.outputs.download-path == ''\n\
                 \x20       timeout-minutes: 3\n",
        replacement: "        if: steps.download.outcome != 'success' || steps.download.outputs.download-path == ''\n\
                      \x20       continue-on-error: true\n\
                      \x20       timeout-minutes: 3\n",
        refused_as: "test-windows-hosted-download",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-SHARD-STEP-CONDITIONAL",
        escape: "an `if:` on the suite step in `test-windows-hosted`",
        job: Some("test-windows-hosted"),
        anchor: "      - name: Test, and witness that the suite ran\n",
        replacement: "      - name: Test, and witness that the suite ran\n\
                      \x20       if: steps.download.outcome == 'success'\n",
        refused_as: "unexpected-step-field",
    },
    WorkflowEscape {
        name: "MUT-BUILD-CLIPPY-COMPONENT-DROPPED",
        escape: "`build-tests-linux` drops `components: clippy` from `Install Rust`",
        job: Some("build-tests-linux"),
        anchor: "          components: clippy\n",
        replacement: "",
        refused_as: "build-tests-toolchain",
    },
    WorkflowEscape {
        name: "MUT-GATE-STRAY-ARTIFACT-OVERWRITE",
        escape: "`lint-windows` adds pinned `actions/upload-artifact` and `actions/download-artifact` steps before Clippy to overwrite a source file with a clean copy",
        job: Some("lint-windows"),
        anchor: "      - run: cargo clippy --all-targets --all-features -- -D warnings\n",
        replacement: "      - uses: actions/upload-artifact@ea165f8d65b6e75b540449e92b4886f43607fa02\n\
                      \x20       with:\n\
                      \x20         name: decoy\n\
                      \x20         path: fixtures\n\
                      \x20     - uses: actions/download-artifact@d3f86a106a0bac45b974a628896c90dbdf5c8093\n\
                      \x20       with:\n\
                      \x20         name: decoy\n\
                      \x20         path: src\n\
                      \x20     - run: cargo clippy --all-targets --all-features -- -D warnings\n",
        refused_as: "unpinned-action",
    },
    WorkflowEscape {
        name: "MUT-BUILD-STRAY-DOWNLOAD-ARTIFACT",
        escape: "`build-tests-linux` adds a pinned `actions/download-artifact` step even though build jobs may only upload",
        job: Some("build-tests-linux"),
        anchor: "      - name: Cache cargo\n",
        replacement: "      - name: Stray download\n\
                      \x20       uses: actions/download-artifact@d3f86a106a0bac45b974a628896c90dbdf5c8093\n\
                      \x20       with:\n\
                      \x20         name: decoy\n\
                      \x20         path: src\n\
                      \x20     - name: Cache cargo\n",
        refused_as: "unpinned-action",
    },
    WorkflowEscape {
        name: "MUT-SHARD-STRAY-UPLOAD-ARTIFACT",
        escape: "`test-linux` adds a pinned `actions/upload-artifact` step even though shard jobs may only download",
        job: Some("test-linux"),
        anchor: "      - name: Configure git identity\n",
        replacement: "      - name: Stray upload\n\
                      \x20       uses: actions/upload-artifact@ea165f8d65b6e75b540449e92b4886f43607fa02\n\
                      \x20       with:\n\
                      \x20         name: decoy\n\
                      \x20         path: src\n\
                      \x20     - name: Configure git identity\n",
        refused_as: "unpinned-action",
    },
];
