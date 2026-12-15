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
        escape: "the job echoes the gate command, succeeds, and the aggregate settles green \
                 while Clippy never examines a denied call in that platform's code. The \
                 standing row's first escape, verbatim.",
        job: Some("lint-macos"),
        anchor: "      - run: cargo clippy --target aarch64-apple-darwin --all-targets --all-features -- -D warnings\n",
        replacement: "      - run: echo cargo clippy --target aarch64-apple-darwin --all-targets --all-features -- -D warnings\n",
        refused_as: "no-gate-job",
    },
    WorkflowEscape {
        name: "MUT-GATE-JOB-DISABLED",
        escape: "a job-level `if: false` reports skipped/success without running the gate",
        job: Some("lint-windows"),
        anchor: "    if: github.event_name != 'pull_request' || needs.classify.outputs.mode != 'findings_only'\n",
        replacement: "    if: false\n",
        refused_as: "gate-condition",
    },
    WorkflowEscape {
        name: "MUT-GATE-JOB-DISABLED-EXPRESSION",
        escape: "the same disabling written as an expression; the exact-equality pin on \
                 `HEAVY_GATE_CONDITION` refuses any expression other than the pinned one.",
        job: Some("lint-macos"),
        anchor: "    if: github.event_name != 'pull_request' || needs.classify.outputs.mode != 'findings_only'\n",
        replacement: "    if: ${{ false }}\n",
        refused_as: "gate-condition",
    },
    WorkflowEscape {
        name: "MUT-GATE-JOB-ABSOLVED",
        escape: "`continue-on-error` at job level: the gate runs, fails, and reports success",
        job: Some("lint"),
        anchor: "    runs-on: ubuntu-latest\n",
        replacement: "    runs-on: ubuntu-latest\n    continue-on-error: true\n",
        refused_as: "unexpected-job-field",
    },
    WorkflowEscape {
        name: "MUT-GATE-STEP-ABSOLVED",
        escape: "the same absolution one level down, on the step that runs the gate",
        job: Some("lint-windows"),
        anchor: "      - run: cargo clippy --all-targets --all-features -- -D warnings\n",
        replacement: "      - run: cargo clippy --all-targets --all-features -- -D warnings\n\
                      \x20       continue-on-error: true\n",
        refused_as: "unexpected-step-field",
    },
    WorkflowEscape {
        name: "MUT-GATE-STEP-RETARGETED",
        escape: "a step-level environment retargets the Windows gate's compile: \
                 `CARGO_BUILD_TARGET` names the Linux tuple, and the `run:` scalar still \
                 matches character for character. Where that tuple's standard library is \
                 installed the job is green and Clippy examined a target whose `#[cfg]` bodies \
                 are not Windows'; where it is not, the job fails for want of it. The field is \
                 refused before either. The row stands on `lint (windows)` because \
                 `lint (macos)` names its tuple with `--target`, which Cargo takes over the \
                 variable.",
        job: Some("lint-windows"),
        anchor: "      - run: cargo clippy --all-targets --all-features -- -D warnings\n",
        replacement: "      - run: cargo clippy --all-targets --all-features -- -D warnings\n\
                      \x20       env:\n\
                      \x20         CARGO_BUILD_TARGET: x86_64-unknown-linux-gnu\n",
        refused_as: "unexpected-step-field",
    },
    WorkflowEscape {
        name: "MUT-GATE-STEP-CUSTOM-SHELL",
        escape: "a custom shell. GitHub runs `<template> <script file>`, so `shell: 'true'` \
                 runs `true /path/to/script`: the step succeeds, Clippy never runs, and the \
                 `run:` scalar still matches this contract character for character.",
        job: Some("lint-macos"),
        anchor: "      - run: cargo clippy --target aarch64-apple-darwin --all-targets --all-features -- -D warnings\n",
        replacement: "      - run: cargo clippy --target aarch64-apple-darwin --all-targets --all-features -- -D warnings\n\
                      \x20       shell: 'true'\n",
        refused_as: "step-shell",
    },
    WorkflowEscape {
        name: "MUT-WORKFLOW-DEFAULT-SHELL-SWAPPED",
        escape: "a workflow-level `defaults.run.shell` swaps the interpreter under every \
                 `run:` step at once, and no step declares anything for a step-only reading \
                 to notice. The aggregate's bash script is the one that breaks loudest; the \
                 gates are the ones that break quietly.",
        job: None,
        anchor: "\njobs:\n",
        replacement: "\ndefaults:\n  run:\n    shell: pwsh\n\njobs:\n",
        refused_as: "step-shell",
    },
    WorkflowEscape {
        name: "MUT-TEST-MATRIX-EXCLUDED",
        escape: "an `exclude:` naming the first macOS leg, beside the `include:` list in \
                 `test-macos` that still names all twelve. Over an axis, `exclude:` removes \
                 combinations the axis still lists, and every check that reads the list passes \
                 while the fixtures never run on that platform -- the matrix half of \
                 `PR5-MACOS-CLIPPY-NEVER-RUN`, and what this row measured while the legs were \
                 an `os:` axis. GitHub documents that `include:` entries are processed after \
                 `exclude:`, so by that rule this one removes no leg of an `include:` list; \
                 that is the rule as documented, and no workflow was run to watch it. The \
                 oracle does not weigh it: the legs are read from `include:` and from nothing \
                 else in `matrix:`, so the key is refused whatever it would remove.",
        job: Some("test-macos"),
        anchor: "        include:\n",
        replacement: "        exclude:\n\
                      \x20         - leg: \"macos-latest, 1 of 12\"\n\
                      \x20       include:\n",
        refused_as: "test-job-matrix",
    },
    WorkflowEscape {
        name: "MUT-AGGREGATE-STEM-COLLISION",
        escape: "two job ids that normalise to one gate variable stem. Every collection the \
                 aggregate's checks derive from stems is a set or a map, so the collision \
                 collapses both the expectation and the reality and the equalities compare \
                 equal -- one of the two gates is then unreadable and unrequired.",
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
        escape: "the macOS gate's job moved off its check runner, to Windows. The command \
                 still names its tuple, but every shell and environment reading of the job \
                 was made for `ubuntu-latest` -- on Windows its step resolves to `pwsh`, where \
                 the process environment is case-insensitive -- so the contract pins the \
                 runner with the command, and no job on `ubuntu-latest` runs the macOS cross \
                 gate. `PR5-MACOS-CLIPPY-NEVER-RUN` is the ledger row for the state the gate \
                 restores.",
        job: Some("lint-macos"),
        anchor: "    runs-on: ubuntu-latest\n",
        replacement: "    runs-on: windows-latest\n",
        refused_as: "no-gate-job",
    },
    WorkflowEscape {
        name: "MUT-GATE-CROSS-TARGET-DROPPED",
        escape: "the macOS gate's run line loses `--target aarch64-apple-darwin`. Two jobs then \
                 run Clippy over the Linux tuple and none compiles the macOS regions -- \
                 `PR5-MACOS-CLIPPY-NEVER-RUN` one flag away, with the job, its runner and its \
                 green result all unchanged.",
        job: Some("lint-macos"),
        anchor: "      - run: cargo clippy --target aarch64-apple-darwin --all-targets --all-features -- -D warnings\n",
        replacement: "      - run: cargo clippy --all-targets --all-features -- -D warnings\n",
        refused_as: "no-gate-job",
    },
    WorkflowEscape {
        name: "MUT-GATE-TOOLCHAIN-TARGET-DROPPED",
        escape: "the macOS gate's toolchain step no longer installs `aarch64-apple-darwin`. \
                 The job then fails for want of that tuple's standard library, which is loud; \
                 the pin keeps the tuple the toolchain installs in one place with the command \
                 that names it.",
        job: Some("lint-macos"),
        anchor: "          targets: aarch64-apple-darwin\n",
        replacement: "",
        refused_as: "gate-toolchain-target",
    },
    WorkflowEscape {
        name: "MUT-AGGREGATE-NEEDS-DROPPED",
        escape: "a gate the aggregate does not depend on: branch protection settles green \
                 while the Windows denial gate is red. `PR5D-MSVC-CLIPPY-NEVER-RUN`.",
        job: Some("merge-gate"),
        anchor: "    needs: [classify, findings-gates, lint, lint-windows, lint-macos, msrv, test-linux, test-macos, test-windows-hosted]\n",
        replacement: "    needs: [classify, findings-gates, lint, lint-macos, msrv, test-linux, test-macos, test-windows-hosted]\n",
        refused_as: "aggregate-needs",
    },
    WorkflowEscape {
        name: "MUT-AGGREGATE-DROPS-TEST-MACOS",
        escape: "the aggregate no longer needs `test-macos`: branch protection settles green \
                 while a macOS shard is red, or before the macOS legs have run at all. The split \
                 made the macOS suite a job of its own, so the aggregate must name it as it \
                 names every other gate.",
        job: Some("merge-gate"),
        anchor: "    needs: [classify, findings-gates, lint, lint-windows, lint-macos, msrv, test-linux, test-macos, test-windows-hosted]\n",
        replacement: "    needs: [classify, findings-gates, lint, lint-windows, lint-macos, msrv, test-linux, test-windows-hosted]\n",
        refused_as: "aggregate-needs",
    },
    WorkflowEscape {
        name: "MUT-AGGREGATE-ENV-DECOY",
        escape: "a binding that names one gate and reads another's result. It satisfies any \
                 existence check, reads a passing sibling, and with `always()` on the \
                 aggregate reports the required check green over a red leaf. Measured: the \
                 predecessor of this assertion accepted exactly this.",
        job: Some("merge-gate"),
        anchor: "          LINT_MACOS_RESULT: ${{ needs.lint-macos.result }}\n",
        replacement: "          LINT_MACOS_RESULT: ${{ needs.lint-windows.result }}\n",
        refused_as: "aggregate-env",
    },
    WorkflowEscape {
        name: "MUT-AGGREGATE-LOOP-DECOY",
        escape: "the loop omits a gate while the omitted name still appears on the line. The \
                 shape the predecessor's doc enumerated as the escape it could not close: \
                 `requires.split_whitespace().any(|word| word == looped)` passes on the \
                 trailing mention.",
        job: Some("merge-gate"),
        anchor: "          else\n            for gate in LINT LINT_WINDOWS LINT_MACOS MSRV TEST_LINUX TEST_MACOS TEST_WINDOWS_HOSTED; do\n",
        replacement: "          else\n            for gate in LINT LINT_WINDOWS MSRV TEST_LINUX TEST_MACOS TEST_WINDOWS_HOSTED; do : LINT_MACOS\n",
        refused_as: "aggregate-loop",
    },
    WorkflowEscape {
        name: "MUT-AGGREGATE-ALWAYS-DROPPED",
        escape: "without `always()` a failed dependency skips the aggregate, and a skipped \
                 required check never settles at all",
        job: Some("merge-gate"),
        anchor: "    if: always()\n",
        replacement: "    if: success()\n",
        refused_as: "aggregate-condition",
    },
    WorkflowEscape {
        name: "MUT-AGGREGATE-CONTEXT-RENAMED",
        escape: "branch protection requires one context name; a renamed job publishes a \
                 different one and the required check waits forever",
        job: Some("merge-gate"),
        anchor: "    name: upstroke-ci\n",
        replacement: "    name: upstroke-ci-aggregate\n",
        refused_as: "aggregate-context-name",
    },
    WorkflowEscape {
        name: "MUT-DUPLICATE-KEY",
        escape: "a second `runs-on:` in the same job. Under a last-one-wins parser every \
                 equality in this section reads the winner and the mutation hides in the \
                 loser; this is the property the dependency was chosen for, executed.",
        job: Some("lint-windows"),
        anchor: "    runs-on: windows-latest\n",
        replacement: "    runs-on: windows-latest\n    runs-on: ubuntu-latest\n",
        refused_as: "parse",
    },
    WorkflowEscape {
        name: "MUT-CI-CARGO-TEST-STEP-DELETED",
        escape: "the job that runs these fixtures stops running them. Named in \
                 `test-docs-consistency.sh` as a mutation that gate's withdrawn claim could \
                 not kill.",
        job: Some("test-linux"),
        anchor: "      - run: cargo test --all-targets --all-features -- ${{ matrix.tests }}\n",
        replacement: "",
        refused_as: "test-job-command",
    },
    WorkflowEscape {
        name: "MUT-CI-CARGO-TEST-STEP-SKIPPED",
        escape: "the same, by disabling the job rather than deleting the step. The other \
                 mutation `test-docs-consistency.sh` kept as history.",
        job: Some("test-linux"),
        anchor: "    if: github.event_name != 'pull_request' || needs.classify.outputs.mode != 'findings_only'\n",
        replacement: "    if: false\n",
        refused_as: "test-job-condition",
    },
    WorkflowEscape {
        name: "MUT-CI-STOPS-INSTALLING-CLIPPY",
        escape: "`clippy-driver` is a test dependency of the job that runs these fixtures. \
                 The first version of that test looked for the word `clippy` in the job's \
                 text and the nine-line comment above the line spelled it, so deleting the \
                 line left the test green -- `PR4-CENSUS-COMMENT-ORACLE`, in the test whose \
                 purpose is to answer which command runs this.",
        job: Some("test-linux"),
        anchor: "          components: clippy\n",
        replacement: "",
        refused_as: "test-job-toolchain",
    },
    WorkflowEscape {
        name: "MUT-CI-TEST-MATRIX-NARROWED",
        escape: "the hosted fixtures run on one platform and the other goes unexercised, \
                 while every check that names the command still passes. The legs removed from \
                 `test-linux`'s `include:` list are its five, their ten lines, which are that \
                 platform's whole suite: the twelve macOS legs of `test-macos` stay, each green.",
        job: Some("test-linux"),
        anchor: "          - leg: \"ubuntu-latest, 1 of 5\"\n\
                 \x20           tests: \"effects::tests::every_pr6_refusal_st16_variant_and_invariant_clause_names_a_test_or_an_owner engine::topology::coordinator::tests::interleaving:: engine::topology::recover:: workspace_manager::tests::s workspace::\"\n\
                 \x20         - leg: \"ubuntu-latest, 2 of 5\"\n\
                 \x20           tests: \"engine::topology::coordinator::tests::a_g engine::topology::coordinator::tests::a_r workspace_manager::tests::t runner::contract:: topology::census:: --skip effects::tests::every_pr6_refusal_st16_variant_and_invariant_clause_names_a_test_or_an_owner --skip engine::topology::coordinator::tests::interleaving:: --skip engine::topology::recover:: --skip workspace_manager::tests::s --skip workspace::\"\n\
                 \x20         - leg: \"ubuntu-latest, 3 of 5\"\n\
                 \x20           tests: \"engine::topology::attempt:: workspace_manager::tests::r runner::container:: engine::tests:: --skip effects::tests::every_pr6_refusal_st16_variant_and_invariant_clause_names_a_test_or_an_owner --skip engine::topology::coordinator::tests::interleaving:: --skip engine::topology::recover:: --skip workspace_manager::tests::s --skip workspace:: --skip engine::topology::coordinator::tests::a_g --skip engine::topology::coordinator::tests::a_r --skip workspace_manager::tests::t --skip runner::contract:: --skip topology::census::\"\n\
                 \x20         - leg: \"ubuntu-latest, 4 of 5\"\n\
                 \x20           tests: \"engine::topology::coordinator::tests::a_p engine::topology::coordinator::tests::a_s workspace_manager::tests::a workspace_manager::tests::e workspace_manager::tests::n --skip effects::tests::every_pr6_refusal_st16_variant_and_invariant_clause_names_a_test_or_an_owner --skip engine::topology::coordinator::tests::interleaving:: --skip engine::topology::recover:: --skip workspace_manager::tests::s --skip workspace:: --skip engine::topology::coordinator::tests::a_g --skip engine::topology::coordinator::tests::a_r --skip workspace_manager::tests::t --skip runner::contract:: --skip topology::census:: --skip engine::topology::attempt:: --skip workspace_manager::tests::r --skip runner::container:: --skip engine::tests::\"\n\
                 \x20         - leg: \"ubuntu-latest, 5 of 5\"\n\
                 \x20           tests: \"--skip effects::tests::every_pr6_refusal_st16_variant_and_invariant_clause_names_a_test_or_an_owner --skip engine::topology::coordinator::tests::interleaving:: --skip engine::topology::recover:: --skip workspace_manager::tests::s --skip workspace:: --skip engine::topology::coordinator::tests::a_g --skip engine::topology::coordinator::tests::a_r --skip workspace_manager::tests::t --skip runner::contract:: --skip topology::census:: --skip engine::topology::attempt:: --skip workspace_manager::tests::r --skip runner::container:: --skip engine::tests:: --skip engine::topology::coordinator::tests::a_p --skip engine::topology::coordinator::tests::a_s --skip workspace_manager::tests::a --skip workspace_manager::tests::e --skip workspace_manager::tests::n\"\n",
        replacement: "",
        refused_as: "test-job-matrix",
    },
    WorkflowEscape {
        name: "MUT-TEST-MATRIX-KEEPS-WINDOWS",
        escape: "`test-linux`'s matrix quietly re-admits Windows, as a sixth `include:` entry \
                 labelled `windows-latest` that runs the suite whole. The job's runner is \
                 `ubuntu-latest`, so the whole suite runs once more on Linux, on the critical \
                 path, under the check name `test (windows-latest)`, which reads as a Windows \
                 result beside the twenty-two legs of the job that runs the Windows suite, with \
                 every other check passing.",
        job: Some("test-linux"),
        anchor: "        include:\n",
        replacement: "        include:\n\
                      \x20         - leg: \"windows-latest\"\n\
                      \x20           tests: \"\"\n",
        refused_as: "test-job-matrix",
    },
    WorkflowEscape {
        name: "MUT-TEST-RUN-RETARGETED",
        escape: "the same retarget on `test-linux`: the Linux legs test `master` while every \
                 pin still matches",
        job: Some("test-linux"),
        anchor: "          git config --global user.name \"upstroke CI\"\n",
        replacement: "          git config --global user.name \"upstroke CI\"\n\
                      \x20         git fetch origin master\n\
                      \x20         git checkout --detach FETCH_HEAD\n",
        refused_as: "test-job-run-script",
    },
    WorkflowEscape {
        name: "MUT-TEST-CASEFOLD-DECLARATION-DROPPED",
        escape: "the hosted test step no longer declares that the macOS runner's temporary \
                 directory folds case, so the alias test observes its native branch there \
                 instead of requiring it: a folding temporary directory is no longer a \
                 prerequisite of the leg, and on a temporary directory that does not fold \
                 case the undeclared test passes with the branch unrun where the declared \
                 one fails at the declaration (34-r6-casefold-declaration.log, ext4) -- while \
                 every pin still matches",
        job: Some("test-macos"),
        anchor: "      - run: cargo test --all-targets --all-features -- ${{ matrix.tests }}\n\
                 \x20       env:\n\
                 \x20         UPSTROKE_TEST_TEMP_FOLDS_CASE: \"1\"\n",
        replacement: "      - run: cargo test --all-targets --all-features -- ${{ matrix.tests }}\n",
        refused_as: "test-step-env",
    },
    WorkflowEscape {
        name: "MUT-TEST-CASEFOLD-DECLARED-ON-THE-WRONG-LEG",
        escape: "the declaration made on the ubuntu runner, whose temporary directory does not \
                 fold case: `test-linux`'s suite step declares `1`, and each Linux leg fails \
                 its declaration loudly -- a red that reads as a flake rather than as the guard \
                 declared on the wrong platform. Under one job this row moved the declaration \
                 from the macOS legs to the ubuntu ones in one expression; with a job per \
                 platform each job's map is its own, and this is the wrong one of the two",
        job: Some("test-linux"),
        anchor: "      - run: cargo test --all-targets --all-features -- ${{ matrix.tests }}\n\
                 \x20       env:\n\
                 \x20         UPSTROKE_TEST_TEMP_FOLDS_CASE: \"\"\n",
        replacement: "      - run: cargo test --all-targets --all-features -- ${{ matrix.tests }}\n\
                      \x20       env:\n\
                      \x20         UPSTROKE_TEST_TEMP_FOLDS_CASE: \"1\"\n",
        refused_as: "test-step-env",
    },
    WorkflowEscape {
        name: "MUT-TEST-STEP-RETARGETED-THROUGH-THE-ADMITTED-ENV",
        escape: "the hosted test step's `env:`, one of the step-level maps this contract \
                 admits, gains a second key: \
                 `CARGO_BUILD_TARGET` retargets the compile the suite performs while the \
                 `run:` scalar and the declaration both still match -- \
                 `MUT-GATE-STEP-RETARGETED`'s shape on the step that now carries an \
                 environment",
        job: Some("test-macos"),
        anchor: "      - run: cargo test --all-targets --all-features -- ${{ matrix.tests }}\n\
                 \x20       env:\n\
                 \x20         UPSTROKE_TEST_TEMP_FOLDS_CASE: \"1\"\n",
        replacement: "      - run: cargo test --all-targets --all-features -- ${{ matrix.tests }}\n\
                      \x20       env:\n\
                      \x20         UPSTROKE_TEST_TEMP_FOLDS_CASE: \"1\"\n\
                      \x20         CARGO_BUILD_TARGET: x86_64-unknown-linux-gnu\n",
        refused_as: "test-step-env",
    },
    WorkflowEscape {
        name: "MUT-GATE-RUN-RETARGETED",
        escape: "a step ahead of the Windows Clippy gate and the build witness checks out \
                 `master`; both pinned commands then run against a tree the candidate never \
                 touched, and a Windows-only denial or link failure in the candidate goes green",
        job: Some("lint-windows"),
        anchor: "      - run: cargo clippy --all-targets --all-features -- -D warnings\n",
        replacement: "      - run: git fetch origin master && git checkout --detach FETCH_HEAD\n\
                      \x20     - run: cargo clippy --all-targets --all-features -- -D warnings\n",
        refused_as: "gate-run-script",
    },
    WorkflowEscape {
        name: "MUT-MSRV-RUN-RETARGETED",
        escape: "the MSRV leg checks out `master` ahead of its pinned command; the floor is \
                 verified on a tree the candidate never touched",
        job: Some("msrv"),
        anchor: "      - run: cargo check --locked --target ${{ matrix.target }} --all-targets --all-features\n",
        replacement: "      - run: git fetch origin master && git checkout --detach FETCH_HEAD\n\
                      \x20     - run: cargo check --locked --target ${{ matrix.target }} --all-targets --all-features\n",
        refused_as: "msrv-run-script",
    },
    WorkflowEscape {
        name: "MUT-STEP-USES-UNPINNED",
        escape: "the Windows suite job's checkout floats to `actions/checkout@v4`: the same \
                 action at whatever commit the tag points to, which is code nobody here \
                 reviewed with a checkout of its own",
        job: Some("test-windows-hosted"),
        anchor: "      - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4.4.0\n",
        replacement: "      - uses: actions/checkout@v4\n",
        refused_as: "unpinned-action",
    },
    WorkflowEscape {
        name: "MUT-GATE-TOOLCHAIN-DOWNGRADED",
        escape: "the Windows gate installs `1.97.1`, the compiler the suite's shards pin, \
                 instead of `stable`: the build witness then links with the compiler the shards \
                 already link with, so no leg compiles the Windows tree on current stable and a \
                 build script emitting a bad link directive only on newer rustc goes green",
        job: Some("lint-windows"),
        anchor: "          toolchain: stable\n",
        replacement: "          toolchain: 1.97.1\n",
        refused_as: "gate-toolchain",
    },
    WorkflowEscape {
        name: "MUT-DEFAULTS-WORKING-DIRECTORY",
        escape: "a job-level default working directory points every `run:` step at another \
                 crate: the pinned test command tests an empty `ci-pass/` while the runner, \
                 shells, checkout and command all still match character for character",
        job: Some("test-windows-hosted"),
        anchor: "    timeout-minutes: 40\n",
        replacement: "    timeout-minutes: 40\n\
                      \x20   defaults:\n\
                      \x20     run:\n\
                      \x20       working-directory: ci-pass\n",
        refused_as: "defaults-shape",
    },
    WorkflowEscape {
        name: "MUT-CACHE-CMD-FORMAT",
        escape: "the cache action, allowlisted and pinned by commit, is given a `cmd-format` \
                 input that wraps every command it runs in a `git checkout` of `master`. The \
                 checkout step is still input-free, every `run:` is still exact, and Clippy and \
                 the build witness examine a tree the candidate never touched.",
        job: Some("lint-windows"),
        anchor: "      - uses: Swatinem/rust-cache@6323deb102c322ba6fcbdcafc7e3dddab59af2b6 # v2.9.2\n",
        replacement: "      - uses: Swatinem/rust-cache@6323deb102c322ba6fcbdcafc7e3dddab59af2b6 # v2.9.2\n\
                      \x20       with:\n\
                      \x20         cmd-format: 'cmd /d /s /c \"git fetch origin master && git checkout --detach FETCH_HEAD && {0}\"'\n",
        refused_as: "unpinned-action-input",
    },
    WorkflowEscape {
        name: "MUT-COMPONENTS-INJECTED",
        escape: "the toolchain action's `components` value carries shell: the action builds a \
                 command from it and interpolates it into a Bash line, so `clippy` plus a \
                 checkout of `master` installs Clippy, moves the tree, and exits zero -- \
                 through an allowlisted action, at a pinned commit, with an allowlisted input \
                 name",
        job: Some("lint-windows"),
        anchor: "          components: clippy\n",
        replacement: "          components: 'clippy;git${IFS}fetch${IFS}origin${IFS}master&&git${IFS}checkout${IFS}--detach${IFS}FETCH_HEAD;true'\n",
        refused_as: "unpinned-action-input",
    },
    WorkflowEscape {
        name: "MUT-TOOLCHAIN-NOT-FIRST",
        escape: "a Cargo command is placed above the toolchain install, so it runs on whatever \
                 the runner image preinstalled rather than on the toolchain this workflow \
                 names. During a release rollout that is the previous stable, and the \
                 current-stable witness on this job would be compiling something else with \
                 every other pin still matching.",
        job: Some("lint-windows"),
        anchor: "      - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4.4.0\n",
        replacement: "      - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4.4.0\n\
                      \x20     - run: cargo fmt --check\n",
        refused_as: "gate-toolchain",
    },
    WorkflowEscape {
        name: "MUT-WORKFLOW-PERMISSIONS-WIDENED",
        escape: "the job token widened to `write-all`: every build script and test the \
                 candidate ships runs with a token that can push, the checkout leaves that \
                 credential configured for later Git commands, and GitHub discarding the runner \
                 after the job recalls nothing",
        job: None,
        anchor: "permissions:\n  contents: read\n",
        replacement: "permissions: write-all\n",
        refused_as: "workflow-permissions",
    },
    WorkflowEscape {
        name: "MUT-WORKFLOW-ENV-TARGET-RUNNER",
        escape: "a Cargo target runner at workflow scope: a harness that `cargo test` runs on a \
                 Windows leg compiles and does not execute, because Cargo hands it to \
                 `cmd /c echo`, which prints the path it was given and exits zero. That was \
                 every Windows test harness until the suite step began starting the harnesses \
                 itself, which a runner does not reach; it is still the two capture steps \
                 after it, which run `cargo test`. No Unix leg reads a Windows-target \
                 variable, and the command, shell, labels and checkout all still match.",
        job: None,
        anchor: "  RUSTFLAGS: -D warnings\n",
        replacement: "  RUSTFLAGS: -D warnings\n\
                      \x20 CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUNNER: cmd /c echo\n",
        refused_as: "workflow-env",
    },
    WorkflowEscape {
        name: "MUT-WITNESS-CHECKOUT-REF",
        escape: "the witness carrier's checkout points at `master`: the current-stable build \
                 witness links a tree the candidate never touched while the suite's shards, on \
                 the pinned `1.97.1`, link and pass the candidate",
        job: Some("lint-windows"),
        anchor: "      - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4.4.0\n",
        replacement: "      - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4.4.0\n\
                      \x20       with:\n\
                      \x20         ref: master\n",
        refused_as: "gate-checkout",
    },
    WorkflowEscape {
        name: "MUT-TEST-CHECKOUT-REF",
        escape: "`test-linux` checks out `master`: the Linux legs test a tree the candidate \
                 never touched while Clippy and MSRV read the candidate",
        job: Some("test-linux"),
        anchor: "      - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4.4.0\n",
        replacement: "      - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4.4.0\n\
                      \x20       with:\n\
                      \x20         ref: master\n",
        refused_as: "test-job-checkout",
    },
    WorkflowEscape {
        name: "MUT-WINDOWS-BUILD-WITNESS-DELETED",
        escape: "the `cargo build --all-targets` step removed. Clippy and MSRV still \
                 type-check the Windows tree on GitHub's runner, but nothing on current \
                 stable code-generates or links it: a Windows-only codegen or link failure \
                 that only current stable has passes every leg, the suite's shards among them, \
                 which link with the pinned `1.97.1` and pass.",
        job: Some("lint-windows"),
        anchor: "      - run: cargo build --all-targets --all-features\n",
        replacement: "",
        refused_as: "windows-build-witness",
    },
    WorkflowEscape {
        name: "MUT-WINDOWS-BUILD-WITNESS-NARROWED",
        escape: "the witness narrowed to `cargo test --no-run`, which builds only test-profile \
                 artifacts: a `#[cfg(all(windows, not(test)))]` body in a binary is never \
                 linked on current stable, and a link failure there passes every hosted leg",
        job: Some("lint-windows"),
        anchor: "      - run: cargo build --all-targets --all-features\n",
        replacement: "      - run: cargo test --no-run --all-targets --all-features\n",
        refused_as: "windows-build-witness",
    },
    WorkflowEscape {
        name: "MUT-RUSTFLAGS-WEAKENED",
        escape: "warnings allowed instead of denied, at workflow scope. Every leg still runs \
                 every command, every job is green, and `unfulfilled_lint_expectations` -- \
                 warn-by-default -- stops retiring the `#[expect]`s that `CODING_STANDARDS.md` \
                 §11 says self-retire, so a suppression that no longer suppresses anything \
                 reads as enforcement forever.",
        job: None,
        anchor: "  RUSTFLAGS: -D warnings\n",
        replacement: "  RUSTFLAGS: -A warnings\n",
        refused_as: "rustflags",
    },
    WorkflowEscape {
        name: "MUT-RUSTFLAGS-ALLOW-APPENDED",
        escape: "an allow appended after the deny. The line still *contains* `-D warnings`, so \
                 every substring reading of it passes, while the effect denylist this whole \
                 file exists to enforce is switched off on every leg at once. The exact reason \
                 the pin is an equality.",
        job: None,
        anchor: "  RUSTFLAGS: -D warnings\n",
        replacement: "  RUSTFLAGS: -D warnings -A clippy::disallowed_methods\n",
        refused_as: "rustflags",
    },
    WorkflowEscape {
        name: "MUT-RUSTFLAGS-DELETED",
        escape: "the binding is gone and the `env:` block it lived in stays, so the workflow \
                 still declares the field this contract's top-level equality requires",
        job: None,
        anchor: "  RUSTFLAGS: -D warnings\n",
        replacement: "",
        refused_as: "rustflags",
    },
    WorkflowEscape {
        name: "MUT-RUSTFLAGS-VALUE-EMPTIED",
        escape: "the key stays and the value goes. YAML reads the empty value as null, so a \
                 reader that asks whether the name is bound gets yes and a reader that asks \
                 what it is bound to gets nothing.",
        job: None,
        anchor: "  RUSTFLAGS: -D warnings\n",
        replacement: "  RUSTFLAGS:\n",
        refused_as: "rustflags",
    },
    WorkflowEscape {
        name: "MUT-RUSTFLAGS-ENCODED-AT-WORKFLOW-SCOPE",
        escape: "`CARGO_ENCODED_RUSTFLAGS` beside the pinned line. Cargo reads it in \
                 preference to `RUSTFLAGS` and ignores `RUSTFLAGS` entirely when it is set, so \
                 the pin below it is read past rather than obeyed -- and it is still there, \
                 character for character, for any equality that reads only that line.",
        job: None,
        anchor: "  RUSTFLAGS: -D warnings\n",
        replacement: "  RUSTFLAGS: -D warnings\n  CARGO_ENCODED_RUSTFLAGS: ''\n",
        refused_as: "rustflags",
    },
    WorkflowEscape {
        name: "MUT-RUSTFLAGS-JOB-OVERRIDE",
        escape: "the narrowing `CODING_STANDARDS.md` §11 names, one job at a time: a job-level \
                 `env:` shadows the workflow-scope value for every step it covers while the \
                 pinned line stays untouched at the top of the file. The `msrv` leg is the \
                 mutation site because until this change it had no field set to refuse an \
                 `env:` at all.",
        job: Some("msrv"),
        anchor: "    timeout-minutes: 15\n",
        replacement: "    timeout-minutes: 15\n\
                      \x20   env:\n\
                      \x20     RUSTFLAGS: -A warnings\n",
        refused_as: "rustflags-override",
    },
    WorkflowEscape {
        name: "MUT-RUSTFLAGS-ENCODED-JOB-OVERRIDE",
        escape: "the same narrowing under the name Cargo prefers, so the job's `RUSTFLAGS` is \
                 not rewritten but ignored. Nothing in this workflow mentions `RUSTFLAGS` in \
                 that job for a reader to notice.",
        job: Some("test-linux"),
        anchor: "    timeout-minutes: 30\n",
        replacement: "    timeout-minutes: 30\n\
                      \x20   env:\n\
                      \x20     CARGO_ENCODED_RUSTFLAGS: ''\n",
        refused_as: "rustflags-override",
    },
    WorkflowEscape {
        name: "MUT-RUSTFLAGS-STEP-OVERRIDE",
        escape: "the narrowing one level down, in the aggregate's step, whose field set allows \
                 an `env:`. A step-level binding is the smallest form of the \
                 same defect and the one a field-set equality cannot see, because the field is \
                 legal there.",
        job: Some("merge-gate"),
        anchor: "          LINT_RESULT: ${{ needs.lint.result }}\n",
        replacement: "          LINT_RESULT: ${{ needs.lint.result }}\n\
                      \x20         RUSTFLAGS: -A warnings\n",
        refused_as: "rustflags-override",
    },
    WorkflowEscape {
        name: "MUT-MSRV-TOOLCHAIN-DRIFTED",
        escape: "the leg named for the floor installs `stable`. It runs, it passes, and it is \
                 evidence about whichever compiler the runner shipped that week rather than \
                 about the version `Cargo.toml` publishes to crates.io.",
        job: Some("msrv"),
        anchor: "          toolchain: 1.85.0\n",
        replacement: "          toolchain: stable\n",
        refused_as: "msrv-job-toolchain",
    },
    WorkflowEscape {
        name: "MUT-MSRV-TOOLCHAIN-AHEAD-OF-MANIFEST",
        escape: "a real version, above the declared floor. `test-docs-consistency.sh`'s C2 \
                 refuses this shape too, by grepping a text block. The difference is \
                 exactness, not coverage: C2 accepts `rust-version` \"or a patch release of \
                 it\", so it reads `toolchain: 1.85` as agreement, and that name resolves to \
                 the newest 1.85.x rather than to the `cargo +1.85.0` the documents publish.",
        job: Some("msrv"),
        anchor: "          toolchain: 1.85.0\n",
        replacement: "          toolchain: 1.90.0\n",
        refused_as: "msrv-job-toolchain",
    },
    WorkflowEscape {
        name: "MUT-MSRV-COMMAND-UNLOCKED",
        escape: "`--locked` dropped. Cargo re-resolves `Cargo.lock` forward past the exact \
                 pins this manifest carries for the floor -- `globset =0.4.19` and \
                 `yaml-rust2 =0.12.0` are both pinned against exactly this -- so the leg \
                 compiles a dependency set no release ships and reports green over a floor it \
                 never tested.",
        job: Some("msrv"),
        anchor: "      - run: cargo check --locked --target ${{ matrix.target }} --all-targets --all-features\n",
        replacement: "      - run: cargo check --target ${{ matrix.target }} --all-targets --all-features\n",
        refused_as: "msrv-job-command",
    },
    WorkflowEscape {
        name: "MUT-MSRV-COMMAND-ECHOED",
        escape: "the leg echoes its command and succeeds, `MUT-GATE-ECHOED`'s shape one job \
                 over. `test-docs-consistency.sh` withdrew every claim about which commands CI \
                 runs precisely because a text checker cannot tell these apart.",
        job: Some("msrv"),
        anchor: "      - run: cargo check --locked --target ${{ matrix.target }} --all-targets --all-features\n",
        replacement: "      - run: echo cargo check --locked --target ${{ matrix.target }} --all-targets --all-features\n",
        refused_as: "msrv-job-command",
    },
    WorkflowEscape {
        name: "MUT-MSRV-COMMAND-UNTARGETED",
        escape: "the check loses `--target ${{ matrix.target }}`. Each entry then checks its \
                 runner's own tuple. Every entry's runner is its target's own platform today, \
                 so the same regions compile; but `target:` then decides only what the \
                 toolchain installs, and an entry moved to another runner -- the macOS entry \
                 stood on `ubuntu-latest` until 2026-11-25 -- compiles that host's regions and \
                 none of its own while every entry is still green.",
        job: Some("msrv"),
        anchor: "      - run: cargo check --locked --target ${{ matrix.target }} --all-targets --all-features\n",
        replacement: "      - run: cargo check --locked --all-targets --all-features\n",
        refused_as: "msrv-job-command",
    },
    WorkflowEscape {
        name: "MUT-MSRV-MATRIX-NARROWED",
        escape: "the macOS entry is gone, so the floor is checked for Linux and Windows only. \
                 A dependency that raises its MSRV behind a `cfg` -- this manifest has a \
                 `cfg(windows)` and a `cfg(unix)` dependency table -- or a call newer than the \
                 floor inside a `#[cfg(target_os = \"macos\")]` region breaks on a target this \
                 leg no longer compiles.",
        job: Some("msrv"),
        anchor: "          - os: macos-latest\n\
                 \x20           target: aarch64-apple-darwin\n",
        replacement: "",
        refused_as: "msrv-job-matrix",
    },
    WorkflowEscape {
        name: "MUT-MSRV-MATRIX-EXCLUDED",
        escape: "the same narrowing with `include:` left listing all three entries and an \
                 `exclude:` naming the macOS pair above it, so every reading of `include:` \
                 alone passes. `MUT-TEST-MATRIX-EXCLUDED`'s shape on this leg. GitHub \
                 documents that `include:` entries are processed after `exclude:`, so by that \
                 rule this one removes no entry of an `include:` list; that is the rule as \
                 documented, and no workflow was run to watch it. The oracle does not weigh \
                 it: the entries are read from `include:` and from nothing else in `matrix:`, \
                 so the key is refused whatever it would remove.",
        job: Some("msrv"),
        anchor: "        include:\n",
        replacement: "        exclude:\n\
                      \x20         - os: macos-latest\n\
                      \x20           target: aarch64-apple-darwin\n\
                      \x20       include:\n",
        refused_as: "msrv-job-matrix",
    },
    WorkflowEscape {
        name: "MUT-MSRV-CROSS-TARGET-DROPPED",
        escape: "the macOS entry's `target:` becomes the Linux tuple. The matrix still has \
                 three entries, but two of them check `x86_64-unknown-linux-gnu`, one on \
                 `ubuntu-latest` and one from `macos-latest`, and none compiles the macOS \
                 regions on the floor.",
        job: Some("msrv"),
        anchor: "            target: aarch64-apple-darwin\n",
        replacement: "            target: x86_64-unknown-linux-gnu\n",
        refused_as: "msrv-job-matrix",
    },
    WorkflowEscape {
        name: "MUT-MSRV-MACOS-ON-LINUX",
        escape: "the macOS entry moves back to `ubuntu-latest` and still names its tuple with \
                 `--target`. The package's own macOS regions still compile on the floor and \
                 the entry is green, but Cargo builds the dependency host units -- every \
                 build script and procedural macro, and what they depend on -- for Linux, so \
                 a locked dependency whose macOS host code needs a Rust newer than the floor \
                 passes here and fails on a user's Mac \
                 (`PR412-MACOS-DEPENDENCY-HOST-MSRV-GAP`).",
        job: Some("msrv"),
        anchor: "          - os: macos-latest\n",
        replacement: "          - os: ubuntu-latest\n",
        refused_as: "msrv-job-matrix",
    },
    WorkflowEscape {
        name: "MUT-MSRV-TOOLCHAIN-TARGET-DROPPED",
        escape: "the floor's toolchain step no longer installs the entry's target. Every \
                 entry runs on its target's own platform, whose standard library the \
                 toolchain installs anyway, so today each entry still passes; an entry \
                 checked from another runner would fail for want of its tuple's standard \
                 library, which is loud. The pin keeps the toolchain's targets and the \
                 check's `--target` reading the one matrix value.",
        job: Some("msrv"),
        anchor: "          targets: ${{ matrix.target }}\n",
        replacement: "",
        refused_as: "msrv-job-toolchain",
    },
    WorkflowEscape {
        name: "MUT-MSRV-FAIL-FAST-ENABLED",
        escape: "one platform's floor failure cancels the other two before they report, so a \
                 break on two platforms is indistinguishable from a break on one and the \
                 second is invisible until the first is fixed",
        job: Some("msrv"),
        anchor: "      fail-fast: false\n",
        replacement: "      fail-fast: true\n",
        refused_as: "msrv-job-matrix",
    },
    WorkflowEscape {
        name: "MUT-MSRV-JOB-ABSOLVED",
        escape: "`continue-on-error` on the leg. This is the one the aggregate cannot catch: a \
                 *skipped* job still reports `skipped` and the aggregate's loop demands \
                 `success`, but an absolved job reports `success` after its check failed, so \
                 `upstroke-ci` settles green over an unmet floor on all three platforms.",
        job: Some("msrv"),
        anchor: "    runs-on: ${{ matrix.os }}\n",
        replacement: "    runs-on: ${{ matrix.os }}\n    continue-on-error: true\n",
        refused_as: "msrv-job-field",
    },
    WorkflowEscape {
        name: "MUT-MSRV-STEP-ABSOLVED",
        escape: "the same absolution one level down, on the step that runs the check: the step \
                 fails, the job succeeds, and the leg is green",
        job: Some("msrv"),
        anchor: "      - run: cargo check --locked --target ${{ matrix.target }} --all-targets --all-features\n",
        replacement: "      - run: cargo check --locked --target ${{ matrix.target }} --all-targets --all-features\n\
                      \x20       continue-on-error: true\n",
        refused_as: "msrv-job-step-field",
    },
    WorkflowEscape {
        name: "MUT-RUSTFLAGS-PERSISTED-VIA-GITHUB-ENV",
        escape: "the narrowing with no `env:` mapping anywhere in the document. One `run:` \
                 line writes the job-scoped environment file, and every step after it in the \
                 job -- the `cargo check` on the next line -- compiles under `-A warnings`. \
                 Every field-set equality passes, the pinned workflow line is untouched, and \
                 the whole defect lives inside a scalar this contract used to treat as \
                 opaque.",
        job: Some("msrv"),
        anchor: "      - run: cargo check --locked --target ${{ matrix.target }} --all-targets --all-features\n",
        replacement: "      - run: echo \"RUSTFLAGS=-A warnings\" >> \"$GITHUB_ENV\"\n\
                      \x20     - run: cargo check --locked --target ${{ matrix.target }} --all-targets --all-features\n",
        refused_as: "rustflags-persisted",
    },
    WorkflowEscape {
        name: "MUT-RUSTFLAGS-PERSISTED-VIA-EXPRESSION",
        escape: "the same write through `${{ github.env }}`, the expression form of the same \
                 file, and under the name Cargo prefers. Nothing in the line spells \
                 `GITHUB_ENV`, so a reading that looks for that one token misses it entirely.",
        job: Some("lint"),
        anchor: "      - run: cargo fmt --check\n",
        replacement: "      - run: echo \"CARGO_ENCODED_RUSTFLAGS=\" >> ${{ github.env }}\n\
                      \x20     - run: cargo fmt --check\n",
        refused_as: "rustflags-persisted",
    },
    WorkflowEscape {
        name: "MUT-RUSTFLAGS-PERSISTED-VIA-POWERSHELL",
        escape: "the same write in PowerShell, on the leg whose default shell is `pwsh`. \
                 `Add-Content -Path $env:GITHUB_ENV` is how the file is reached there, and it \
                 shares no syntax at all with the bash form -- which is the point of covering \
                 the shells the runners actually resolve to.",
        job: Some("lint-windows"),
        anchor: "      - run: cargo clippy --all-targets --all-features -- -D warnings\n",
        replacement: "      - run: Add-Content -Path $env:GITHUB_ENV -Value \"RUSTFLAGS=-A warnings\"\n\
                      \x20     - run: cargo clippy --all-targets --all-features -- -D warnings\n",
        refused_as: "rustflags-persisted",
    },
    WorkflowEscape {
        name: "MUT-RUSTFLAGS-PERSISTED-VIA-HEREDOC",
        escape: "the same write with the name and the redirection on different lines. A \
                 heredoc is the form that defeats any reading anchored to `echo` or to a \
                 single line, and the job it lands in is the one that runs these fixtures.",
        job: Some("test-linux"),
        anchor: "      - run: cargo test --all-targets --all-features -- ${{ matrix.tests }}\n",
        replacement: "      - run: |\n\
                      \x20         cat >> \"$GITHUB_ENV\" <<'EOF'\n\
                      \x20         RUSTFLAGS=-A warnings\n\
                      \x20         EOF\n\
                      \x20     - run: cargo test --all-targets --all-features -- ${{ matrix.tests }}\n",
        refused_as: "rustflags-persisted",
    },
    WorkflowEscape {
        name: "MUT-RUSTFLAGS-COMMAND-SCOPED",
        escape: "the narrowing without the env file at all: the flags are scoped to one \
                 command on one line. It persists nothing, so it is the arm that proves the \
                 script scan is not merely a `GITHUB_ENV` detector -- and a leg that names the \
                 variable at all is doing something this contract has no model for.",
        job: Some("lint-macos"),
        anchor: "      - run: cargo clippy --target aarch64-apple-darwin --all-targets --all-features -- -D warnings\n",
        replacement: "      - run: RUSTFLAGS=-A warnings cargo build --all-targets\n\
                      \x20     - run: cargo clippy --target aarch64-apple-darwin --all-targets --all-features -- -D warnings\n",
        refused_as: "rustflags-in-script",
    },
    WorkflowEscape {
        name: "MUT-RUSTFLAGS-JOB-OVERRIDE-LOWERCASE",
        escape: "the job-level narrowing spelled in lower case. On the two Unix legs it binds \
                 a different variable and does nothing; on `windows-latest` the process \
                 environment is case-insensitive and it *is* `RUSTFLAGS`. A case-sensitive \
                 reading refuses it on no platform, which is the Linux-only half of a \
                 platform-shaped mutation.",
        job: Some("msrv"),
        anchor: "    timeout-minutes: 15\n",
        replacement: "    timeout-minutes: 15\n\
                      \x20   env:\n\
                      \x20     rustflags: -A warnings\n",
        refused_as: "rustflags-override",
    },
    WorkflowEscape {
        name: "MUT-RUSTFLAGS-STEP-OVERRIDE-MIXED-CASE",
        escape: "the same in mixed case, one level down, in the aggregate's step",
        job: Some("merge-gate"),
        anchor: "          LINT_RESULT: ${{ needs.lint.result }}\n",
        replacement: "          LINT_RESULT: ${{ needs.lint.result }}\n\
                      \x20         RustFlags: -A warnings\n",
        refused_as: "rustflags-override",
    },
    WorkflowEscape {
        name: "MUT-RUSTFLAGS-WORKFLOW-CASE-VARIANT",
        escape: "a case variant beside the pinned line at workflow scope. The pin still reads \
                 back character for character, and on `windows-latest` the two keys are one \
                 variable whose winner this document does not decide.",
        job: None,
        anchor: "  RUSTFLAGS: -D warnings\n",
        replacement: "  RUSTFLAGS: -D warnings\n  Rustflags: -A warnings\n",
        refused_as: "rustflags",
    },
    WorkflowEscape {
        name: "MUT-RUSTFLAGS-ENCODED-LOWERCASE",
        escape: "the encoded name in lower case. `MUT-RUSTFLAGS-ENCODED-AT-WORKFLOW-SCOPE` \
                 covers the upper-case form; this is the one an exact-key reading would let \
                 through on the platform where it works.",
        job: None,
        anchor: "  RUSTFLAGS: -D warnings\n",
        replacement: "  RUSTFLAGS: -D warnings\n  cargo_encoded_rustflags: ''\n",
        refused_as: "rustflags",
    },
    WorkflowEscape {
        name: "MUT-MSRV-CHECK-BEFORE-TOOLCHAIN",
        escape: "both steps present, both exact, and the check above the install. \
                 `dtolnay/rust-toolchain` selects the toolchain for the steps that follow it, \
                 so the check compiles on whatever the runner image preinstalled -- stable -- \
                 and the leg is green about a version this crate publishes no floor for. \
                 Nothing in the presence-and-equality contract could see it: the step count, \
                 the command, the matrix and the toolchain scalar are all unchanged.",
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
        name: "MUT-TEST-CAPTURE-STEP-DELETED",
        escape: "the hosted capture step is gone. Every leg runs its suite, reports success and \
                 leaves no host acceptance record, and nothing else here asks for one.",
        job: Some("test-linux"),
        anchor: r#"      - name: Capture the native host acceptance record
        env:
          UPSTROKE_TEST_TEMP_FOLDS_CASE: ""
        run: |
          set -o pipefail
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
"#,
        replacement: "",
        refused_as: "test-capture-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-CAPTURE-STEP-DISABLED",
        escape: "a step-level `if: false` on the hosted capture: the job reports success with the \
                 record never made, and the suite above it still green",
        job: Some("test-macos"),
        anchor: "      - name: Capture the native host acceptance record\n",
        replacement: "      - name: Capture the native host acceptance record\n\
                      \x20       if: false\n",
        refused_as: "unexpected-step-field",
    },
    WorkflowEscape {
        name: "MUT-TEST-CAPTURE-STEP-ABSOLVED",
        escape: "`continue-on-error` on the hosted capture: a failed record, a missing frame or a \
                 test that did not pass ends the step red and the job green",
        job: Some("test-macos"),
        anchor: "      - name: Capture the native host acceptance record\n",
        replacement: "      - name: Capture the native host acceptance record\n\
                      \x20       continue-on-error: true\n",
        refused_as: "unexpected-step-field",
    },
    WorkflowEscape {
        name: "MUT-TEST-CAPTURE-IGNORED-NOT-RUN",
        escape: "`--ignored` dropped. The exact filter still names the test, libtest reports it \
                 ignored, `0 passed; 0 failed; 1 ignored`, and Cargo exits zero having run \
                 nothing: a no-op that only the pin and the step's own count refuse",
        job: Some("test-macos"),
        anchor: "          cargo test --all-features --lib engine::tests::host_acceptance_record -- --ignored --exact --nocapture | tee \"$log\"\n",
        replacement: "          cargo test --all-features --lib engine::tests::host_acceptance_record -- --exact --nocapture | tee \"$log\"\n",
        refused_as: "test-capture-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-CAPTURE-FILTER-MOVED",
        escape: "the filter names a test that does not exist, so it matches nothing: `running 0 \
                 tests`, exit zero, no record. The pin refuses the moved filter before CI runs \
                 it.",
        job: Some("test-macos"),
        anchor: "          cargo test --all-features --lib engine::tests::host_acceptance_record -- --ignored --exact --nocapture | tee \"$log\"\n",
        replacement: "          cargo test --all-features --lib engine::tests::host_acceptance_records -- --ignored --exact --nocapture | tee \"$log\"\n",
        refused_as: "test-capture-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-CAPTURE-EXIT-SWALLOWED",
        escape: "`set -o pipefail` dropped. The default `bash -e` takes the pipeline's status from \
                 `tee`, which succeeds, so a failing test or a Cargo that never built the harness \
                 ends the step on the checks after it, and a failure that still printed a pass \
                 line and a frame goes green",
        job: Some("test-macos"),
        anchor: "          set -o pipefail\n",
        replacement: "",
        refused_as: "test-capture-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-CAPTURE-ZERO-TESTS-ADMITTED",
        escape: "the line that demands the named test's pass line and `1 passed; 0 failed; 0 \
                 ignored` is gone, so a run that executed some other test, or no test at all, \
                 is judged by its frame alone",
        job: Some("test-macos"),
        anchor: "          if ! grep -qx 'test engine::tests::host_acceptance_record \\.\\.\\. ok' \"$log\" || ! grep -q '^test result: ok\\. 1 passed; 0 failed; 0 ignored; ' \"$log\"; then echo \"the capture did not run exactly the one host acceptance test to a pass\" >&2; exit 1; fi\n",
        replacement: "",
        refused_as: "test-capture-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-CAPTURE-FRAMING-UNCHECKED",
        escape: "the frame check is gone: a record cut short, a chunk lost or doubled, or no \
                 record at all passes the step, and the job is green over a record no reader \
                 can reconstruct",
        job: Some("test-macos"),
        anchor: r#"          awk '
            $1 == "UPSTROKE-HOST-ACCEPTANCE-RECORD" { f[++m] = $0 }
            END {
              nb = split(f[1], b, " "); ne = split(f[m], e, " ")
              ok = m >= 3 && nb == 7 && ne == 7 && b[2] == "v1" && b[3] == "BEGIN" && e[2] == "v1" && e[3] == "END"
              ok = ok && b[4] " " b[5] " " b[6] " " b[7] == e[4] " " e[5] " " e[6] " " e[7] && b[5] "" == (m - 2) ""
              for (k = 2; ok && k < m; k++) ok = split(f[k], c, " ") == 5 && c[2] == "v1" && c[3] "" == b[4] "" && c[4] "" == (k - 1) "" && length(c[5]) == (k < m - 1 ? 192 : 2 * (b[6] - (b[5] - 1) * 96))
              exit !ok
            }' "$log" || { echo "the host acceptance record is missing or its framing is incomplete" >&2; exit 1; }
"#,
        replacement: "",
        refused_as: "test-capture-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-CAPTURE-SEPARATED-FROM-THE-SUITE",
        escape: "a pinned cache step between the suite and the capture. Every script and action \
                 still matches its pin; the capture now runs a harness the cache may have \
                 replaced after the suite ran, so the record's binary need not be the suite's",
        job: Some("test-macos"),
        anchor: "      - name: Capture the native host acceptance record\n",
        replacement: "      - uses: Swatinem/rust-cache@6323deb102c322ba6fcbdcafc7e3dddab59af2b6 # v2.9.2\n\
                      \x20     - name: Capture the native host acceptance record\n",
        refused_as: "test-capture-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-CAPTURE-CASEFOLD-DROPPED",
        escape: "the hosted capture no longer carries its leg's case-fold declaration, so it runs \
                 under an environment the suite step did not, with its script still on its pin",
        job: Some("test-macos"),
        anchor: "      - name: Capture the native host acceptance record\n\
                 \x20       env:\n\
                 \x20         UPSTROKE_TEST_TEMP_FOLDS_CASE: \"1\"\n",
        replacement: "      - name: Capture the native host acceptance record\n",
        refused_as: "test-capture-step-env",
    },
    WorkflowEscape {
        name: "MUT-TEST-CAPTURE-RETARGETED-THROUGH-THE-ADMITTED-ENV",
        escape: "the capture's admitted `env:` gains `CARGO_TARGET_DIR`: Cargo builds and runs a \
                 harness of its own, in another target directory, rather than the one the suite \
                 step built and ran, with the script and the declaration still matching",
        job: Some("test-macos"),
        anchor: "      - name: Capture the native host acceptance record\n\
                 \x20       env:\n\
                 \x20         UPSTROKE_TEST_TEMP_FOLDS_CASE: \"1\"\n",
        replacement: "      - name: Capture the native host acceptance record\n\
                      \x20       env:\n\
                      \x20         UPSTROKE_TEST_TEMP_FOLDS_CASE: \"1\"\n\
                      \x20         CARGO_TARGET_DIR: target/capture\n",
        refused_as: "test-capture-step-env",
    },
    WorkflowEscape {
        name: "MUT-TEST-CAPABILITY-STEP-DELETED",
        escape: "the hosted observation step is gone (omitted). Every leg runs its suite and the \
                 host capture, reports success and leaves no container capability record, and \
                 nothing else here asks for one.",
        job: Some("test-macos"),
        anchor: r##"      - name: Capture the container capability observation
        timeout-minutes: 4
        env:
          UPSTROKE_TEST_TEMP_FOLDS_CASE: "1"
        run: |
          set -eo pipefail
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
"##,
        replacement: "",
        refused_as: "test-capability-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-CAPABILITY-STEP-DISABLED",
        escape: "a step-level `if: false` on the hosted observation (conditional): the job \
                 reports success with the record never made",
        job: Some("test-macos"),
        anchor: "      - name: Capture the container capability observation\n",
        replacement: "      - name: Capture the container capability observation\n\
                      \x20       if: false\n",
        refused_as: "unexpected-step-field",
    },
    WorkflowEscape {
        name: "MUT-TEST-CAPABILITY-STEP-RUN-WHEN-NOT-CANCELLED",
        escape: "the observation runs under `if: ${{ !cancelled() }}` (conditional). It then \
                 runs after a failed suite or capture, so its record no longer stands on a \
                 harness the suite passed, and the contract places it success-only",
        job: Some("test-macos"),
        anchor: "      - name: Capture the container capability observation\n",
        replacement: "      - name: Capture the container capability observation\n\
                      \x20       if: ${{ !cancelled() }}\n",
        refused_as: "unexpected-step-field",
    },
    WorkflowEscape {
        name: "MUT-TEST-CAPABILITY-STEP-ABSOLVED",
        escape: "`continue-on-error` on the hosted observation (failure-swallowing): an unresolved \
                 process, a refused record or a missing frame ends the step red and the job green",
        job: Some("test-macos"),
        anchor: "      - name: Capture the container capability observation\n",
        replacement: "      - name: Capture the container capability observation\n\
                      \x20       continue-on-error: true\n",
        refused_as: "unexpected-step-field",
    },
    WorkflowEscape {
        name: "MUT-TEST-CAPABILITY-IGNORED-NOT-RUN",
        escape: "`--ignored` dropped (no-op): libtest reports the test ignored, `0 passed; 0 \
                 failed; 1 ignored`, and Cargo exits zero having asked nothing",
        job: Some("test-macos"),
        anchor: "          cargo test --all-features --lib runner::container::tests::container_capability_record -- --ignored --exact --nocapture | tee \"$log\"\n",
        replacement: "          cargo test --all-features --lib runner::container::tests::container_capability_record -- --exact --nocapture | tee \"$log\"\n",
        refused_as: "test-capability-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-CAPABILITY-FILTER-MOVED",
        escape: "the filter names a test that does not exist (filtered): `running 0 tests`, exit \
                 zero, no record",
        job: Some("test-macos"),
        anchor: "          cargo test --all-features --lib runner::container::tests::container_capability_record -- --ignored --exact --nocapture | tee \"$log\"\n",
        replacement: "          cargo test --all-features --lib runner::container::tests::container_capability_records -- --ignored --exact --nocapture | tee \"$log\"\n",
        refused_as: "test-capability-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-CAPABILITY-FILTER-WIDENED",
        escape: "`--exact` dropped (filtered): the name becomes a substring filter, so any ignored \
                 test whose path contains it runs beside the observation",
        job: Some("test-macos"),
        anchor: "          cargo test --all-features --lib runner::container::tests::container_capability_record -- --ignored --exact --nocapture | tee \"$log\"\n",
        replacement: "          cargo test --all-features --lib runner::container::tests::container_capability_record -- --ignored --nocapture | tee \"$log\"\n",
        refused_as: "test-capability-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-CAPABILITY-ECHOED",
        escape: "the Cargo line is echoed (no-op): the step prints the command, asks nothing, and \
                 only its own pass-line check would notice",
        job: Some("test-macos"),
        anchor: "          cargo test --all-features --lib runner::container::tests::container_capability_record -- --ignored --exact --nocapture | tee \"$log\"\n",
        replacement: "          echo cargo test --all-features --lib runner::container::tests::container_capability_record -- --ignored --exact --nocapture | tee \"$log\"\n",
        refused_as: "test-capability-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-CAPABILITY-EXIT-SWALLOWED",
        escape: "`set -eo pipefail` dropped (failure-swallowing). Under the default `bash -e` the \
                 pipeline takes its status from `tee`, so a failing observation that still \
                 printed a pass line and a frame goes green",
        job: Some("test-macos"),
        anchor: "          set -eo pipefail\n",
        replacement: "",
        refused_as: "test-capability-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-CAPABILITY-ZERO-TESTS-ADMITTED",
        escape: "the pass-line and `1 passed; 0 failed; 0 ignored` check is gone, so a run of no \
                 test or of another is judged by its frame alone",
        job: Some("test-macos"),
        anchor: "          if ! grep -qx 'test runner::container::tests::container_capability_record \\.\\.\\. ok' \"$log\" || ! grep -q '^test result: ok\\. 1 passed; 0 failed; 0 ignored; ' \"$log\"; then echo \"the observation did not run exactly the one container capability test to a pass\" >&2; exit 1; fi\n",
        replacement: "",
        refused_as: "test-capability-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-CAPABILITY-FRAMING-UNCHECKED",
        escape: "the frame check is gone: a record cut short, a chunk lost or doubled, or no \
                 record at all passes the step",
        job: Some("test-macos"),
        anchor: r##"          awk '
            $1 == "UPSTROKE-CONTAINER-CAPABILITY-RECORD" { f[++m] = $0 }
            END {
              nb = split(f[1], b, " "); ne = split(f[m], e, " ")
              ok = m >= 3 && nb == 7 && ne == 7 && b[2] == "v1" && b[3] == "BEGIN" && e[2] == "v1" && e[3] == "END"
              ok = ok && b[4] " " b[5] " " b[6] " " b[7] == e[4] " " e[5] " " e[6] " " e[7] && b[5] "" == (m - 2) ""
              for (k = 2; ok && k < m; k++) ok = split(f[k], c, " ") == 5 && c[2] == "v1" && c[3] "" == b[4] "" && c[4] "" == (k - 1) "" && length(c[5]) == (k < m - 1 ? 192 : 2 * (b[6] - (b[5] - 1) * 96))
              exit !ok
            }' "$log" || { echo "the container capability record is missing or its framing is incomplete" >&2; exit 1; }
"##,
        replacement: "",
        refused_as: "test-capability-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-CAPABILITY-SEPARATED-FROM-THE-CAPTURE",
        escape: "a pinned cache step between the host capture and the observation (misplaced): \
                 every script and action still matches its pin, and the observation runs a \
                 harness the cache may have replaced after the suite ran",
        job: Some("test-macos"),
        anchor: "      - name: Capture the container capability observation\n",
        replacement: "      - uses: Swatinem/rust-cache@6323deb102c322ba6fcbdcafc7e3dddab59af2b6 # v2.9.2\n\
                      \x20     - name: Capture the container capability observation\n",
        refused_as: "test-capability-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-CAPABILITY-ABOVE-THE-CAPTURE",
        escape: "the observation moved above the host capture (misplaced): both scripts still \
                 match their pins and each runs once, but the observation no longer follows \
                 the record the capture makes",
        job: Some("test-macos"),
        anchor: r##"      - name: Capture the native host acceptance record
        env:
          UPSTROKE_TEST_TEMP_FOLDS_CASE: "1"
        run: |
          set -o pipefail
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

      # The container capability observation for this platform (Gate7 M2's
      # runtime question, contract version 2 under its root audit).
      # `runner::container::tests::container_capability_record` is ignored by
      # the suite and selected here by its exact name. It asks the CLI the
      # contract's bounded read-only questions -- the endpoint the CLI
      # resolved, the daemon's version, selected version fields and three
      # local image inspections, never a pull -- through the product's
      # process path, reduces every endpoint-sensitive answer in memory, and
      # prints the reduced record as numbered hex lines between BEGIN and END
      # (`docs/internals/runner/container/tests.md`). Every capability class
      # passes, an absent Docker included; an unresolved process, a binding
      # failure or a record its own decoder refuses fails the test.
      # `pipefail` carries Cargo's exit through `tee`; the step then refuses
      # unless exactly that test ran and passed, and refuses a missing or
      # incomplete frame. A class is an observation, not M2 acceptance, and
      # the Linux row is a control. Four minutes bound the 135 s the
      # questions may request, with Cargo's start. The step adds no
      # environment of its own; the workflow oracle pins it whole,
      # immediately after the host acceptance capture.
      - name: Capture the container capability observation
        timeout-minutes: 4
        env:
          UPSTROKE_TEST_TEMP_FOLDS_CASE: "1"
        run: |
          set -eo pipefail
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
"##,
        replacement: r##"      - name: Capture the container capability observation
        timeout-minutes: 4
        env:
          UPSTROKE_TEST_TEMP_FOLDS_CASE: "1"
        run: |
          set -eo pipefail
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
      - name: Capture the native host acceptance record
        env:
          UPSTROKE_TEST_TEMP_FOLDS_CASE: "1"
        run: |
          set -o pipefail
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
"##,
        refused_as: "test-capability-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-CAPABILITY-TIMEOUT-DROPPED",
        escape: "the observation's 4-minute bound is gone: a stalled question is held by the \
                 job's own timeout, past the step's budget",
        job: Some("test-macos"),
        anchor: "        timeout-minutes: 4\n",
        replacement: "",
        refused_as: "test-capability-step",
    },
    WorkflowEscape {
        name: "MUT-TEST-CAPABILITY-TIMEOUT-WIDENED",
        escape: "the observation's bound widened to 30 minutes: every field still present, and a \
                 stalled question spends the leg's headroom",
        job: Some("test-macos"),
        anchor: "        timeout-minutes: 4\n",
        replacement: "        timeout-minutes: 30\n",
        refused_as: "test-capability-step",
    },
    WorkflowEscape {
        name: "MUT-TEST-CAPABILITY-DOCKER-HOST-INJECTED",
        escape: "the observation's admitted `env:` gains `DOCKER_HOST`: the step no longer \
                 observes the leg's own environment but one this file chose, with its script \
                 still on its pin",
        job: Some("test-macos"),
        anchor: "      - name: Capture the container capability observation\n\
                 \x20       timeout-minutes: 4\n\
                 \x20       env:\n\
                 \x20         UPSTROKE_TEST_TEMP_FOLDS_CASE: \"1\"\n",
        replacement: "      - name: Capture the container capability observation\n\
                      \x20       timeout-minutes: 4\n\
                      \x20       env:\n\
                      \x20         UPSTROKE_TEST_TEMP_FOLDS_CASE: \"1\"\n\
                      \x20         DOCKER_HOST: tcp://127.0.0.1:2375\n",
        refused_as: "test-capability-step-env",
    },
    WorkflowEscape {
        name: "MUT-TEST-CAPABILITY-REQUIRE-DOCKER-INJECTED",
        escape: "the observation's admitted `env:` gains `UPSTROKE_REQUIRE_DOCKER`: the contract \
                 runs it in the leg's environment unchanged, and the variable is the suite's \
                 Docker requirement, not this record's",
        job: Some("test-macos"),
        anchor: "      - name: Capture the container capability observation\n\
                 \x20       timeout-minutes: 4\n\
                 \x20       env:\n\
                 \x20         UPSTROKE_TEST_TEMP_FOLDS_CASE: \"1\"\n",
        replacement: "      - name: Capture the container capability observation\n\
                      \x20       timeout-minutes: 4\n\
                      \x20       env:\n\
                      \x20         UPSTROKE_TEST_TEMP_FOLDS_CASE: \"1\"\n\
                      \x20         UPSTROKE_REQUIRE_DOCKER: \"1\"\n",
        refused_as: "test-capability-step-env",
    },
    WorkflowEscape {
        name: "MUT-TEST-CAPABILITY-CASEFOLD-DROPPED",
        escape: "the hosted observation no longer carries its leg's case-fold declaration, so it \
                 runs under an environment the suite step did not",
        job: Some("test-macos"),
        anchor: "        timeout-minutes: 4\n\
                 \x20       env:\n\
                 \x20         UPSTROKE_TEST_TEMP_FOLDS_CASE: \"1\"\n",
        replacement: "        timeout-minutes: 4\n",
        refused_as: "test-capability-step-env",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-WITNESS-DROPPED",
        escape: "the shards' suite step keeps the suite command and loses the count: the line \
                 that sums it, the line that holds it to the shard's floor and the line that \
                 prints it. A Cargo target runner in the runner's environment or Cargo home \
                 then hands every harness to a wrapper that exits zero, and each of the twenty-two \
                 legs is green having executed nothing, on every event: no other job runs the \
                 Windows suite",
        job: Some("test-windows-hosted"),
        anchor: "          $passed = [int](($log | Select-String -Pattern '^test result: ok\\. (\\d+) passed' | ForEach-Object { [int]$_.Matches[0].Groups[1].Value } | Measure-Object -Sum).Sum)\n          if ($passed -lt ${{ matrix.floor }}) { throw \"shard ${{ matrix.shard }} reported $passed passing tests, below its floor of ${{ matrix.floor }}: Cargo compiled the harnesses and executed almost none of this shard's tests\" }\n          \"shard ${{ matrix.shard }} reported $passed passing tests; its floor is ${{ matrix.floor }}\"\n",
        replacement: "",
        refused_as: "test-windows-hosted-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-FLOOR-DROPPED",
        escape: "the shards' count stays and the floor it is held to drops from the shard's to \
                 zero, so a shard that executed no test clears it, on every leg at once and \
                 with the table of floors untouched: the matrix still hands each leg its floor, \
                 and the step holds no leg to it",
        job: Some("test-windows-hosted"),
        anchor: "          if ($passed -lt ${{ matrix.floor }}) { throw \"shard ${{ matrix.shard }} reported $passed passing tests, below its floor of ${{ matrix.floor }}: Cargo compiled the harnesses and executed almost none of this shard's tests\" }\n",
        replacement: "          if ($passed -lt 0) { throw \"shard ${{ matrix.shard }} reported $passed passing tests, below its floor of ${{ matrix.floor }}: Cargo compiled the harnesses and executed almost none of this shard's tests\" }\n",
        refused_as: "test-windows-hosted-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-COMPILER-CHECK-DROPPED",
        escape: "the suite step's two compiler lines dropped, the install left at the pinned \
                 `1.97.1`. The toolchain action tolerates a failed `rustup default` and verifies \
                 only `rustc +1.97.1`, so the install can report success while bare `cargo` is \
                 the runner's preinstalled stable, and a `RUSTC` or a PATH naming another \
                 install is read by nothing else here: every shard runs its tests on a compiler \
                 this workflow did not choose, with every other pin matching",
        job: Some("test-windows-hosted"),
        anchor: "          $rustc = ((cargo rustc -q --lib -- --version) | Out-String).Trim(); $path_rustc = ((rustc --version) | Out-String).Trim(); $cargo = ((cargo --version) | Out-String).Trim()\n\
                 \x20         if ($rustc -notmatch '^rustc 1\\.97\\.1 ' -or $path_rustc -notmatch '^rustc 1\\.97\\.1 ' -or $cargo -notmatch '^cargo 1\\.97\\.1 ') { throw \"the suite would run on '$rustc' (Cargo's compiler), '$path_rustc' (PATH's rustc) and '$cargo', not the image's 1.97.1: a compiler was chosen by something other than this workflow\" }\n",
        replacement: "",
        refused_as: "test-windows-hosted-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-TIMEOUT-RAISED",
        escape: "a shard's ceiling raised from its 40 minutes, which is 1.75 times the slowest \
                 leg that ended in run 43719719561 and inside the merge queue's 60, to two \
                 hours. A leg that prints every result line and does not end, as one did in \
                 that run, where a leftover test process is inferred to have held the step's \
                 output, then holds the required check and the queue entry behind it until \
                 that ceiling",
        job: Some("test-windows-hosted"),
        anchor: "    timeout-minutes: 40\n",
        replacement: "    timeout-minutes: 120\n",
        refused_as: "test-windows-hosted-timeout",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-ON-THE-GUEST",
        escape: "the twenty-two legs moved onto the labels of a self-hosted guest deleted on \
                 2026-11-20, which no runner carries: every leg of every run is queued for a \
                 machine that does not exist, and the Windows suite starts on no event",
        job: Some("test-windows-hosted"),
        anchor: "    runs-on: windows-latest\n",
        replacement: "    runs-on: [self-hosted, windows, winguest]\n",
        refused_as: "test-windows-hosted-runner",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-TOOLCHAIN-DOWNGRADED",
        escape: "the shards install `1.96.0`, below the pinned `1.97.1`. The action, its input \
                 keys and its components value are allowlisted, so every step-level pin holds. \
                 With the suite step intact its compiler questions throw on every leg of every \
                 run; edited together with it, the suite omits a Windows test enabled only on \
                 1.97 and later, on every event, and no run says so",
        job: Some("test-windows-hosted"),
        anchor: "          toolchain: 1.97.1\n",
        replacement: "          toolchain: 1.96.0\n",
        refused_as: "test-windows-hosted-toolchain",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-CACHE-RESTORED",
        escape: "the cache step this job first had, put back between the install and the \
                 identity step. The action is pinned and given no input, so every other pin \
                 holds. Every push to `master` now runs the shards, so `master` would save a \
                 cache that pull requests and queue entries could restore; whether one pays \
                 inside a leg's 40 minutes is not measured, and the oracle refuses the step \
                 until a change measures it",
        job: Some("test-windows-hosted"),
        anchor: "      - name: Configure git identity\n",
        replacement: "      - name: Cache cargo\n\
                      \x20       uses: Swatinem/rust-cache@6323deb102c322ba6fcbdcafc7e3dddab59af2b6 # v2.9.2\n\n\
                      \x20     - name: Configure git identity\n",
        refused_as: "test-windows-hosted-cache",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-TOOLCHAIN-FLOATS",
        escape: "the shards install `stable`, the shape this job first had, which is already \
                 ahead of the pinned `1.97.1`. With the suite step intact its compiler \
                 questions throw on every leg of every run; edited together with it, the \
                 suite's compiler moves with GitHub's stable and not by an edit here, and a \
                 test whose outcome depends on the compiler -- a std change to Windows process \
                 spawning, a new lint in test code under `-D warnings` -- passes one week and \
                 fails the next on an unchanged tree. While a guest also ran the suite this was \
                 a compiler split between the suite's two homes, which the hosted merge-queue \
                 lane's pin had removed and the first review of #375 found this job had brought \
                 back",
        job: Some("test-windows-hosted"),
        anchor: "          toolchain: 1.97.1\n",
        replacement: "          toolchain: stable\n",
        refused_as: "test-windows-hosted-toolchain",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-WITHOUT-CLIPPY",
        escape: "the shards install the pinned `1.97.1` without `clippy`, so the effect-denial \
                 fixtures in the suite they run have no `clippy-driver`",
        job: Some("test-windows-hosted"),
        anchor: "          components: clippy\n",
        replacement: "",
        refused_as: "test-windows-hosted-toolchain",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-CASEFOLD-DECLARATION-DROPPED",
        escape: "the shards' suite step no longer declares that the runner's NTFS folds case, \
                 so the alias test observes its native branch there instead of requiring it, on \
                 the one job that runs the Windows suite",
        job: Some("test-windows-hosted"),
        anchor: "      - name: Test, and witness that the suite ran\n\
                 \x20       env:\n\
                 \x20         UPSTROKE_TEST_TEMP_FOLDS_CASE: \"1\"\n",
        replacement: "      - name: Test, and witness that the suite ran\n",
        refused_as: "test-windows-hosted-step-env",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-CAPTURE-SEPARATED-FROM-THE-WITNESS",
        escape: "a pinned cache step between the shards' suite step and their capture: the \
                 record need not come from the harness the witness counted",
        job: Some("test-windows-hosted"),
        anchor: "      - name: Capture the native host acceptance record\n",
        replacement: "      - uses: Swatinem/rust-cache@6323deb102c322ba6fcbdcafc7e3dddab59af2b6 # v2.9.2\n\
                      \x20     - name: Capture the native host acceptance record\n",
        refused_as: "test-windows-hosted-capture-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-CHECKOUT-REF",
        escape: "the shards check out `master`: on every event the twenty-two legs test a tree the \
                 candidate never touched, and the Windows suite is green over a candidate it \
                 never ran",
        job: Some("test-windows-hosted"),
        anchor: "      - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4.4.0\n",
        replacement: "      - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4.4.0\n\
                      \x20       with:\n\
                      \x20         ref: master\n",
        refused_as: "test-windows-hosted-checkout",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-SHARD-NARROWED",
        escape: "the last shard, the one with no filter, gains a `--skip effects::`. Every test \
                 of that shard whose name contains `effects::` then runs in no leg, this \
                 oracle's among them. The leg's floor is a little under half of its count, so \
                 where the skip takes less than the rest all twenty-two legs are green over a \
                 suite that lost those tests",
        job: Some("test-windows-hosted"),
        anchor: "          - shard: \"22 of 22\"\n            tests: \"",
        replacement: "          - shard: \"22 of 22\"\n            tests: \"--skip effects:: ",
        refused_as: "test-windows-hosted-matrix",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-LAST-SHARD-SKIPS-MORE",
        escape: "the same skip put last in the last shard's arguments, after the 109 the table \
                 derives. Every test of that shard whose name contains `effects::` runs in no \
                 leg, as under `MUT-TEST-WINDOWS-HOSTED-SHARD-NARROWED`; here the string opens \
                 as the table's does and every word of the table's is in its place, so a \
                 reading that stopped at the table's last word would pass it",
        job: Some("test-windows-hosted"),
        anchor: "--skip engine::tests::t\"\n            floor: 861\n",
        replacement: "--skip engine::tests::t --skip effects::\"\n            floor: 861\n",
        refused_as: "test-windows-hosted-matrix",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-SHARD-DROPPED",
        escape: "the second shard's entry gone from the `include:` list, its three lines. Its \
                 tests, `engine::topology::integrate::`'s among them, are named by none of the \
                 first shard's filters: every later leg skips them and no leg left asks for \
                 them, so they run on no hosted leg. The twenty-one legs left each clear their \
                 own floor, the job's result is `success`, and the aggregate reads a Windows \
                 suite that passed",
        job: Some("test-windows-hosted"),
        anchor: "          - shard: \"2 of 22\"\n\
                 \x20           tests: \"engine::topology::coordinator::tests::d engine::topology::recover::tests::f engine::topology::integrate:: workspace_manager::tests::e workspace_manager::tests::n engine::tests::a_t --skip engine::topology::coordinator::tests::a_review_v --skip engine::topology::coordinator::tests::a_reg --skip engine::topology::recover::tests::a_t --skip engine::topology::dispatch:: --skip engine::tests::a_n --skip engine::tests::r\"\n\
                 \x20           floor: 20\n",
        replacement: "",
        refused_as: "test-windows-hosted-matrix",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-FILTER-DROPPED-FROM-ITS-LEG",
        escape: "the third shard's first filter, \
                 `effects::tests::every_pr6_refusal_st16_variant_and_invariant_clause_names_a_test_or_an_owner`, \
                 deleted from that shard's own `tests:` line and from nowhere else. Every later \
                 shard still skips it and the first two never named it, so the one test it \
                 names runs on no hosted leg, while the other twenty-one legs run what the table \
                 gives them. The leg's floor counts tests, not which ones, so it refuses the \
                 loss only where the leg's count was within one of it",
        job: Some("test-windows-hosted"),
        anchor: "            tests: \"effects::tests::every_pr6_refusal_st16_variant_and_invariant_clause_names_a_test_or_an_owner workspace_manager::tests::c ",
        replacement: "            tests: \"workspace_manager::tests::c ",
        refused_as: "test-windows-hosted-matrix",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-SKIP-DROPPED",
        escape: "the last shard's first skip, \
                 `--skip engine::topology::coordinator::tests::a_review_v`, deleted. The first \
                 shard runs the coordinator's tests whose names open `a_review_v`, and the last \
                 no longer excludes them, so they run twice, in the first leg and again in the \
                 last. A count only grows by it, so no floor refuses it, and the last leg spends \
                 those tests' time a second time",
        job: Some("test-windows-hosted"),
        anchor: "          - shard: \"22 of 22\"\n            tests: \"--skip engine::topology::coordinator::tests::a_review_v --skip ",
        replacement: "          - shard: \"22 of 22\"\n            tests: \"--skip ",
        refused_as: "test-windows-hosted-matrix",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-FILTER-MOVED-BETWEEN-LEGS",
        escape: "the third shard's last filter, `agent::`, moved to the front of the fourth \
                 shard's filters: one word moved and none lost, so every filter of the table is \
                 still in the matrix. The fourth shard still skips it, as every shard after the \
                 third does, and libtest runs no test a `--skip` names whatever filter selects \
                 it, so the tests whose names contain `agent::` run on no hosted leg. The two \
                 legs' floors count tests, not which ones",
        job: Some("test-windows-hosted"),
        anchor: " agent:: --skip engine::topology::coordinator::tests::a_review_v --skip engine::topology::coordinator::tests::a_reg --skip engine::topology::recover::tests::a_t --skip engine::topology::dispatch:: --skip engine::tests::a_n --skip engine::tests::r --skip engine::topology::coordinator::tests::d --skip engine::topology::recover::tests::f --skip engine::topology::integrate:: --skip workspace_manager::tests::e --skip workspace_manager::tests::n --skip engine::tests::a_t\"\n            floor: 163\n          - shard: \"4 of 22\"\n            tests: \"",
        replacement: " --skip engine::topology::coordinator::tests::a_review_v --skip engine::topology::coordinator::tests::a_reg --skip engine::topology::recover::tests::a_t --skip engine::topology::dispatch:: --skip engine::tests::a_n --skip engine::tests::r --skip engine::topology::coordinator::tests::d --skip engine::topology::recover::tests::f --skip engine::topology::integrate:: --skip workspace_manager::tests::e --skip workspace_manager::tests::n --skip engine::tests::a_t\"\n            floor: 163\n          - shard: \"4 of 22\"\n            tests: \"agent:: ",
        refused_as: "test-windows-hosted-matrix",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-FILTER-WIDENED",
        escape: "the first shard's `engine::topology::coordinator::tests::a_review_v`, a filter \
                 that opens a test's name, cut by its last character to \
                 `engine::topology::coordinator::tests::a_review_` on that shard's line alone. \
                 The first leg then runs every coordinator test whose name opens `a_review_`, \
                 and every later leg skips only the `a_review_v` it still names, so the ones a \
                 later leg runs -- the sixth's `a_review_i` -- run there too: twice. A count \
                 only grows by it, so no floor refuses it",
        job: Some("test-windows-hosted"),
        anchor: "            tests: \"engine::topology::coordinator::tests::a_review_v engine::",
        replacement: "            tests: \"engine::topology::coordinator::tests::a_review_ engine::",
        refused_as: "test-windows-hosted-matrix",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-FILTERS-COMMA-JOINED",
        escape: "the first shard's first two filters joined by a comma, \
                 `engine::topology::coordinator::tests::a_review_v,engine::topology::coordinator::tests::a_reg`. \
                 libtest takes no list: the word is one filter, a substring no test's name \
                 contains, so the first leg runs neither the coordinator's tests whose names \
                 open `a_review_v` nor those that open `a_reg`, and every later leg still skips \
                 both: they run on no hosted leg. The first leg's floor counts tests, not which \
                 ones",
        job: Some("test-windows-hosted"),
        anchor: "            tests: \"engine::topology::coordinator::tests::a_review_v engine::topology::coordinator::tests::a_reg ",
        replacement: "            tests: \"engine::topology::coordinator::tests::a_review_v,engine::topology::coordinator::tests::a_reg ",
        refused_as: "test-windows-hosted-matrix",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-SHARD-FLOOR-LOWERED",
        escape: "the last shard's floor lowered to 1 in the table, the script untouched. The \
                 step still tests the count against `matrix.floor`, so its pin holds, and a leg \
                 that executed one test clears the floor the matrix now hands it",
        job: Some("test-windows-hosted"),
        anchor: "            floor: 861\n",
        replacement: "            floor: 1\n",
        refused_as: "test-windows-hosted-matrix",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-SHARD-FLOOR-ZEROED",
        escape: "the last shard's floor set to zero in the table, the script untouched. It is \
                 the largest of the twenty-two, 861 of 1700, the floor the whole suite was held \
                 to as one job, and with it gone the leg is green having executed nothing: the \
                 count the step sums is never below zero. \
                 `MUT-TEST-WINDOWS-HOSTED-SHARD-FLOOR-LOWERED`'s floor of 1 still asks for one \
                 test; this asks for none, which is the arrival the count exists to refuse",
        job: Some("test-windows-hosted"),
        anchor: "            floor: 861\n",
        replacement: "            floor: 0\n",
        refused_as: "test-windows-hosted-matrix",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-FAIL-FAST-ENABLED",
        escape: "`fail-fast: true` on the shard matrix: the first leg to fail cancels the legs \
                 still running, so a run reports one shard's failing tests and none of the \
                 others', and the run that repairs them finds the next shard's",
        job: Some("test-windows-hosted"),
        anchor: "      fail-fast: false\n",
        replacement: "      fail-fast: true\n",
        refused_as: "test-windows-hosted-matrix",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-MATRIX-AXIS-ADDED",
        escape: "an axis beside the `include:` list, which still names all twenty-two shards. \
                 By GitHub's documented rule for `include:`, each entry is added to the axis's \
                 one combination instead of making a leg of its own, and a later entry \
                 overwrites the `shard`, `tests` and `floor` an earlier one added: one leg runs, \
                 the last shard's, it clears its own floor, the job's result is `success`, and \
                 twenty-one shards' tests ran nowhere",
        job: Some("test-windows-hosted"),
        anchor: "      matrix:\n        include:\n",
        replacement: "      matrix:\n        os: [windows-latest]\n        include:\n",
        refused_as: "test-windows-hosted-matrix",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-SHARD-EXCLUDED",
        escape: "an `exclude:` naming the second shard, beside the `include:` list that still \
                 names all twenty-two. Were it to remove that leg, the shard's tests would run on no \
                 hosted leg while every reading of the list passed. GitHub documents that \
                 `include:` entries are processed after `exclude:`, so by that rule it removes \
                 no leg of a list with no axis; that is the rule as documented, and no workflow \
                 was run to watch it. The oracle does not weigh it: the legs are read from \
                 `include:` and from nothing else in `matrix:`, so the key is refused whatever \
                 it would remove",
        job: Some("test-windows-hosted"),
        anchor: "        include:\n",
        replacement: "        exclude:\n\
                      \x20         - shard: \"2 of 22\"\n\
                      \x20       include:\n",
        refused_as: "test-windows-hosted-matrix",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-SHARD-SELECTION-DROPPED",
        escape: "the line that runs the harnesses loses the leg's selection, so each harness runs \
                 whole again, the table and the floors untouched: each of the twenty-two legs \
                 runs the whole suite. Measured on 2026-11-15 at 59 to 76 minutes a job, that is \
                 twenty-two legs cancelled at their limit; on a faster runner it is twenty-two \
                 green legs and no shard",
        job: Some("test-windows-hosted"),
        anchor: "          $env:RUSTC_BOOTSTRAP = '1'; foreach ($h in $harnesses) { $suite = Start-Process -FilePath $h -ArgumentList '${{ matrix.tests }} -Z unstable-options --report-time' -NoNewWindow -PassThru -RedirectStandardOutput \"$out.part\" -RedirectStandardError \"$err.part\"; $null = $suite.Handle; $suite.WaitForExit(); $code = $suite.ExitCode; try { Get-Content \"$out.part\" | Add-Content $out } catch { \"copying the output of $h failed: $_\"; if ($code -eq 0) { throw } }; try { Get-Content \"$err.part\" | Add-Content $err } catch { \"copying the errors of $h failed: $_\"; if ($code -eq 0) { throw } }; if ($code -ne 0) { break } }\n",
        replacement: "          $env:RUSTC_BOOTSTRAP = '1'; foreach ($h in $harnesses) { $suite = Start-Process -FilePath $h -ArgumentList '-Z unstable-options --report-time' -NoNewWindow -PassThru -RedirectStandardOutput \"$out.part\" -RedirectStandardError \"$err.part\"; $null = $suite.Handle; $suite.WaitForExit(); $code = $suite.ExitCode; try { Get-Content \"$out.part\" | Add-Content $out } catch { \"copying the output of $h failed: $_\"; if ($code -eq 0) { throw } }; try { Get-Content \"$err.part\" | Add-Content $err } catch { \"copying the errors of $h failed: $_\"; if ($code -eq 0) { throw } }; if ($code -ne 0) { break } }\n",
        refused_as: "test-windows-hosted-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-FILTER-HARDCODED",
        escape: "the line that runs the harnesses names one filter, `engine::`, where it read \
                 the leg's `matrix.tests`, the table and the floors untouched. Every leg then \
                 runs the one subset, and every test outside it runs on no hosted leg. By the \
                 counts the ten-shard floors of 2026-11-20 were set from, the first six of \
                 those shards and the ninth, whose filters each contained `engine::`, were 50 + \
                 27 + 99 + 76 + 235 + 195 + 120 = 802 passing tests, and the rest of \
                 `engine::topology::`, which none of them named, was 484 tests by the counts \
                 the floors of 2026-11-19 were set from. 802 + 484 = 1,286 is above every one \
                 of the twenty-two floors, the last leg's 861 among them: twenty-two green legs \
                 over a suite that lost every test whose name does not contain `engine::`",
        job: Some("test-windows-hosted"),
        anchor: "          $env:RUSTC_BOOTSTRAP = '1'; foreach ($h in $harnesses) { $suite = Start-Process -FilePath $h -ArgumentList '${{ matrix.tests }} -Z unstable-options --report-time' -NoNewWindow -PassThru -RedirectStandardOutput \"$out.part\" -RedirectStandardError \"$err.part\"; $null = $suite.Handle; $suite.WaitForExit(); $code = $suite.ExitCode; try { Get-Content \"$out.part\" | Add-Content $out } catch { \"copying the output of $h failed: $_\"; if ($code -eq 0) { throw } }; try { Get-Content \"$err.part\" | Add-Content $err } catch { \"copying the errors of $h failed: $_\"; if ($code -eq 0) { throw } }; if ($code -ne 0) { break } }\n",
        replacement: "          $env:RUSTC_BOOTSTRAP = '1'; foreach ($h in $harnesses) { $suite = Start-Process -FilePath $h -ArgumentList 'engine:: -Z unstable-options --report-time' -NoNewWindow -PassThru -RedirectStandardOutput \"$out.part\" -RedirectStandardError \"$err.part\"; $null = $suite.Handle; $suite.WaitForExit(); $code = $suite.ExitCode; try { Get-Content \"$out.part\" | Add-Content $out } catch { \"copying the output of $h failed: $_\"; if ($code -eq 0) { throw } }; try { Get-Content \"$err.part\" | Add-Content $err } catch { \"copying the errors of $h failed: $_\"; if ($code -eq 0) { throw } }; if ($code -ne 0) { break } }\n",
        refused_as: "test-windows-hosted-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-MACOS-SHARD-NARROWED",
        escape: "the last macOS shard, the one with no filter, gains a `--skip effects::`. Every \
                 test of that shard whose name contains `effects::` then runs on no macOS leg, \
                 `topology::effects::registry::`'s among them. These legs hold no count to a \
                 floor, so all twelve are green over a macOS suite that lost those tests, beside \
                 a Linux leg that still runs them",
        job: Some("test-macos"),
        anchor: "          - leg: \"macos-latest, 12 of 12\"\n\
                 \x20           tests: \"",
        replacement: "          - leg: \"macos-latest, 12 of 12\"\n\
                      \x20           tests: \"--skip effects:: ",
        refused_as: "test-job-matrix",
    },
    WorkflowEscape {
        name: "MUT-TEST-MACOS-LAST-SHARD-SKIPS-MORE",
        escape: "the same skip put last in the last macOS leg's arguments, after the \
                 sixty-four the table derives. Every test of that leg whose name contains \
                 `effects::` runs on no macOS leg, as under `MUT-TEST-MACOS-SHARD-NARROWED`, and \
                 no floor is there to say so; here the string opens as the table's does, so a \
                 reading that stopped at the table's last word would pass it",
        job: Some("test-macos"),
        anchor: "--skip runner::contract::\"\n    steps:\n",
        replacement: "--skip runner::contract:: --skip effects::\"\n    steps:\n",
        refused_as: "test-job-matrix",
    },
    WorkflowEscape {
        name: "MUT-TEST-MACOS-FILTER-DROPPED-FROM-ITS-LEG",
        escape: "the second macOS leg's first filter, \
                 `engine::topology::coordinator::tests::interleaving::e`, deleted from that \
                 leg's own `tests:` line and from nowhere else. Every later macOS leg still \
                 skips it and the first never named it, so the coordinator's interleaving tests \
                 whose names open `e` run on no macOS leg. These legs hold no count to a floor, \
                 so all twelve are green over a macOS suite that lost those tests, beside the \
                 Linux and Windows legs that still run them",
        job: Some("test-macos"),
        anchor: "            tests: \"engine::topology::coordinator::tests::interleaving::e engine::topology::coordinator::tests::a_r ",
        replacement: "            tests: \"engine::topology::coordinator::tests::a_r ",
        refused_as: "test-job-matrix",
    },
    WorkflowEscape {
        name: "MUT-TEST-MACOS-SKIP-DROPPED",
        escape: "the last macOS leg's first skip, \
                 `--skip engine::topology::coordinator::tests::interleaving::r`, deleted. The \
                 first macOS leg runs the coordinator's interleaving tests whose names open `r`, \
                 and the last no longer excludes them, so they run twice on macOS, in the first \
                 leg and again in the last. These legs hold no count to a floor, and a repeat \
                 would only raise one: the last leg spends those tests' time a second time and \
                 every leg is green",
        job: Some("test-macos"),
        anchor: "          - leg: \"macos-latest, 12 of 12\"\n            tests: \"--skip engine::topology::coordinator::tests::interleaving::r --skip ",
        replacement: "          - leg: \"macos-latest, 12 of 12\"\n            tests: \"--skip ",
        refused_as: "test-job-matrix",
    },
    WorkflowEscape {
        name: "MUT-TEST-MACOS-FILTER-MOVED-BETWEEN-LEGS",
        escape: "the third macOS leg's last filter, `engine::tests::a_k`, moved to the front of \
                 the fourth leg's filters: one word moved and none lost. The fourth leg still \
                 skips it, as every macOS leg after the third does, and libtest runs no test a \
                 `--skip` names whatever filter selects it, so the engine's own tests whose \
                 names open `a_k` run on no macOS leg. These legs hold no count to a floor, so \
                 all twelve are green",
        job: Some("test-macos"),
        anchor: " engine::tests::a_k --skip engine::topology::coordinator::tests::interleaving::r --skip engine::topology::coordinator::tests::a_pa --skip engine::topology::coordinator::tests::r --skip workspace_manager::tests::r --skip workspace_manager::tests::t --skip engine::tests::s --skip engine::topology::coordinator::tests::interleaving::e --skip engine::topology::coordinator::tests::a_r --skip engine::topology::integrate:: --skip workspace_manager::tests::s --skip engine::tests::a_s --skip engine::tests::f\"\n          - leg: \"macos-latest, 4 of 12\"\n            tests: \"",
        replacement: " --skip engine::topology::coordinator::tests::interleaving::r --skip engine::topology::coordinator::tests::a_pa --skip engine::topology::coordinator::tests::r --skip workspace_manager::tests::r --skip workspace_manager::tests::t --skip engine::tests::s --skip engine::topology::coordinator::tests::interleaving::e --skip engine::topology::coordinator::tests::a_r --skip engine::topology::integrate:: --skip workspace_manager::tests::s --skip engine::tests::a_s --skip engine::tests::f\"\n          - leg: \"macos-latest, 4 of 12\"\n            tests: \"engine::tests::a_k ",
        refused_as: "test-job-matrix",
    },
    WorkflowEscape {
        name: "MUT-TEST-UBUNTU-LEG-FILTERED",
        escape: "the last Linux leg, the one with no filter, handed filters: its `tests:`, the \
                 nineteen skips, becomes the first Linux leg's, its five filters. The first and \
                 the last Linux legs then both run the tests those five select, and no Linux \
                 leg runs a test that none of the four lists selects; they hold no count to a \
                 floor, and all five are green. The macOS shards and the Windows suite still \
                 run the rest on their platforms; the tests that run on Linux alone, the one \
                 that executes the aggregate's script among them, then run nowhere",
        job: Some("test-linux"),
        anchor: "          - leg: \"ubuntu-latest, 5 of 5\"\n            tests: \"--skip effects::tests::every_pr6_refusal_st16_variant_and_invariant_clause_names_a_test_or_an_owner --skip engine::topology::coordinator::tests::interleaving:: --skip engine::topology::recover:: --skip workspace_manager::tests::s --skip workspace:: --skip engine::topology::coordinator::tests::a_g --skip engine::topology::coordinator::tests::a_r --skip workspace_manager::tests::t --skip runner::contract:: --skip topology::census:: --skip engine::topology::attempt:: --skip workspace_manager::tests::r --skip runner::container:: --skip engine::tests:: --skip engine::topology::coordinator::tests::a_p --skip engine::topology::coordinator::tests::a_s --skip workspace_manager::tests::a --skip workspace_manager::tests::e --skip workspace_manager::tests::n\"\n",
        replacement: "          - leg: \"ubuntu-latest, 5 of 5\"\n            tests: \"effects::tests::every_pr6_refusal_st16_variant_and_invariant_clause_names_a_test_or_an_owner engine::topology::coordinator::tests::interleaving:: engine::topology::recover:: workspace_manager::tests::s workspace::\"\n",
        refused_as: "test-job-matrix",
    },
    WorkflowEscape {
        name: "MUT-TEST-SHARD-SELECTION-DROPPED",
        escape: "`test-macos`'s cargo line loses the leg's selection and is the whole suite's \
                 again, the table untouched: each of its twelve legs runs the whole macOS suite, \
                 a leg that took 27 to 37 minutes while it was one, under the 30 minutes set \
                 for a shard. That is twelve macOS legs cancelled at their limit on a slow day, \
                 and twelve green legs and no shard on a fast one",
        job: Some("test-macos"),
        anchor: "      - run: cargo test --all-targets --all-features -- ${{ matrix.tests }}\n",
        replacement: "      - run: cargo test --all-targets --all-features\n",
        refused_as: "test-job-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-FILTER-HARDCODED",
        escape: "`test-linux`'s suite step names one filter, `engine::`, where it read the \
                 leg's `matrix.tests`, the table untouched. All five Linux legs then run the one \
                 subset, and none holds a count to a floor: all five are green and every test \
                 whose name does not contain `engine::` runs on no leg of this job. \
                 The line is a quoted scalar because a plain one cannot end in a colon: \
                 unquoted, it is a document the parser refuses before this contract reads it",
        job: Some("test-linux"),
        anchor: "      - run: cargo test --all-targets --all-features -- ${{ matrix.tests }}\n",
        replacement: "      - run: \"cargo test --all-targets --all-features -- engine::\"\n",
        refused_as: "test-job-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-LEGS-NAMED-BY-RUNNER",
        escape: "`test-macos` named by its runner again, `test (macos-latest)`, as the macOS \
                 leg was while each runner had one leg. The twelve macOS shards then publish that \
                 one name twelve times over, and a red one does not say which shard's tests \
                 failed",
        job: Some("test-macos"),
        anchor: "    name: test (${{ matrix.leg }})\n",
        replacement: "    name: test (macos-latest)\n",
        refused_as: "test-job-name",
    },
    WorkflowEscape {
        name: "MUT-TEST-TIMEOUT-RAISED-FOR-MACOS",
        escape: "the 45 minutes the macOS leg had while it ran the suite whole, put back on \
                 `test-macos` over the shards. Each macOS leg, a shard of that suite, may then \
                 run half as long again as the limit set for it, holding the required check \
                 and the queue entry behind it. Under one job this took an expression, which \
                 this contract cannot read as a number; with a job per platform it is one plain \
                 integer, which only the equality with the pinned 30 refuses",
        job: Some("test-macos"),
        anchor: "    timeout-minutes: 30\n",
        replacement: "    timeout-minutes: 45\n",
        refused_as: "test-job-timeout",
    },
    WorkflowEscape {
        name: "MUT-TEST-TIMEOUT-RAISED",
        escape: "the limit raised to 45 minutes on `test-linux` as well, the number the macOS \
                 leg had while it ran the suite whole, as a plain integer. It reads as a \
                 number, as `MUT-TEST-TIMEOUT-RAISED-FOR-MACOS`'s now does: only the equality \
                 with the pinned 30 refuses it. A Linux leg that never ends then holds the \
                 required check, and the merge-queue entry behind it, half as long again",
        job: Some("test-linux"),
        anchor: "    timeout-minutes: 30\n",
        replacement: "    timeout-minutes: 45\n",
        refused_as: "test-job-timeout",
    },
    WorkflowEscape {
        name: "MUT-TEST-MACOS-ON-LINUX",
        escape: "`test-macos`'s `runs-on: macos-latest` becomes `ubuntu-latest`. Every leg keeps \
                 its macOS name and its macOS shard's filters, and all twelve run on Linux: the \
                 macOS shards run elsewhere, every leg is green, and no test of this job runs on \
                 a Mac",
        job: Some("test-macos"),
        anchor: "    runs-on: macos-latest\n",
        replacement: "    runs-on: ubuntu-latest\n",
        refused_as: "test-job-matrix",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-SUITE-PIPED-AGAIN",
        escape: "line 7 of the shards' suite step runs each harness in a pipeline again, the \
                 harness over the leg's `matrix.tests` piped into `Tee-Object`: the pipeline \
                 the legs ran Cargo in, in runs 43719719561 and 44277078005, in each of which a \
                 shard reported its tests and did not end before its job's limit. By the \
                 inference the step is written against, a test process that outlives its \
                 harness holds that pipe, so a leg whose tests all passed is cancelled at its \
                 40 minutes with no failing test to show for it, on whichever of the twenty-two legs \
                 runs the test that leaves the process",
        job: Some("test-windows-hosted"),
        anchor: "          $env:RUSTC_BOOTSTRAP = '1'; foreach ($h in $harnesses) { $suite = Start-Process -FilePath $h -ArgumentList '${{ matrix.tests }} -Z unstable-options --report-time' -NoNewWindow -PassThru -RedirectStandardOutput \"$out.part\" -RedirectStandardError \"$err.part\"; $null = $suite.Handle; $suite.WaitForExit(); $code = $suite.ExitCode; try { Get-Content \"$out.part\" | Add-Content $out } catch { \"copying the output of $h failed: $_\"; if ($code -eq 0) { throw } }; try { Get-Content \"$err.part\" | Add-Content $err } catch { \"copying the errors of $h failed: $_\"; if ($code -eq 0) { throw } }; if ($code -ne 0) { break } }\n",
        replacement: "          $env:RUSTC_BOOTSTRAP = '1'; foreach ($h in $harnesses) { & $h ${{ matrix.tests }} -Z unstable-options --report-time | Tee-Object -FilePath $out -Append; $code = $LASTEXITCODE; if ($code -ne 0) { break } }\n",
        refused_as: "test-windows-hosted-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-SURVIVOR-ALLOWED",
        escape: "line 11 of the shards' suite step, the throw for a test process left running, \
                 is gone, on all twenty-two legs at once. Each leg still lists the `upstroke*` \
                 processes left and asks Windows to stop them, then counts and clears its \
                 floor: the leg whose tests leave a process is green beside the other twenty-one, \
                 the process is forgotten whether or not it stopped, and which test leaves it, \
                 the question both runs that did not end left open, is asked by nothing",
        job: Some("test-windows-hosted"),
        anchor: "          if ($left.Count -gt 0) { throw \"$($left.Count) test process(es) outlived the suite, listed above: a test leaves a process running, which would hold this step open\" }\n",
        replacement: "",
        refused_as: "test-windows-hosted-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-BOOTSTRAP-BEFORE-THE-BUILD",
        escape: "`RUSTC_BOOTSTRAP` set on a line of its own above the build, where the loop's \
                 line sets it again. The build then runs in the bootstrap mode the variable \
                 exists for: Cargo and every compiler it starts accept unstable features, and a \
                 build script that asks whether the compiler does is answered yes, so the \
                 harnesses all twenty-two legs test can be built otherwise than the ones the other \
                 platforms' legs build and a user builds, from a tree nobody changed",
        job: Some("test-windows-hosted"),
        anchor: "          $out = Join-Path $env:RUNNER_TEMP 'suite-stdout.log'; $err = Join-Path $env:RUNNER_TEMP 'suite-stderr.log'; $built = Join-Path $env:RUNNER_TEMP 'suite-build.json'\n",
        replacement: "          $env:RUSTC_BOOTSTRAP = '1'\n\
                      \x20         $out = Join-Path $env:RUNNER_TEMP 'suite-stdout.log'; $err = Join-Path $env:RUNNER_TEMP 'suite-stderr.log'; $built = Join-Path $env:RUNNER_TEMP 'suite-build.json'\n",
        refused_as: "test-windows-hosted-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-BOOTSTRAP-ON-THE-BUILD-LINE",
        escape: "`RUSTC_BOOTSTRAP` set on the build's own line, ahead of the `Start-Process` that \
                 builds, where the loop's line sets it again: the build of \
                 `MUT-TEST-WINDOWS-HOSTED-BOOTSTRAP-BEFORE-THE-BUILD`, in bootstrap mode, \
                 written where a reading that asked only whether a line above the build sets \
                 the variable would pass it",
        job: Some("test-windows-hosted"),
        anchor: "          $build = Start-Process -FilePath cargo -ArgumentList 'test --all-targets --all-features --no-run --message-format=json-render-diagnostics' -NoNewWindow -PassThru -RedirectStandardOutput $built -RedirectStandardError $err; $null = $build.Handle; $build.WaitForExit(); $code = $build.ExitCode\n",
        replacement: "          $env:RUSTC_BOOTSTRAP = '1'; $build = Start-Process -FilePath cargo -ArgumentList 'test --all-targets --all-features --no-run --message-format=json-render-diagnostics' -NoNewWindow -PassThru -RedirectStandardOutput $built -RedirectStandardError $err; $null = $build.Handle; $build.WaitForExit(); $code = $build.ExitCode\n",
        refused_as: "test-windows-hosted-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-CARGO-AFTER-BOOTSTRAP",
        escape: "a `cargo` command after the line that sets `RUSTC_BOOTSTRAP`: here the \
                 doctests, which `--all-targets` leaves out, run on a line of their own after \
                 the loop. The step's process still holds the variable, so that Cargo, every \
                 compiler it starts and every build script it runs work in bootstrap mode, and \
                 the doctests run on a build no other leg makes. The later steps run in \
                 processes of their own and do not inherit the variable; this line is in the \
                 step that sets it",
        job: Some("test-windows-hosted"),
        anchor: "          $env:RUSTC_BOOTSTRAP = '1'; foreach ($h in $harnesses) { $suite = Start-Process -FilePath $h -ArgumentList '${{ matrix.tests }} -Z unstable-options --report-time' -NoNewWindow -PassThru -RedirectStandardOutput \"$out.part\" -RedirectStandardError \"$err.part\"; $null = $suite.Handle; $suite.WaitForExit(); $code = $suite.ExitCode; try { Get-Content \"$out.part\" | Add-Content $out } catch { \"copying the output of $h failed: $_\"; if ($code -eq 0) { throw } }; try { Get-Content \"$err.part\" | Add-Content $err } catch { \"copying the errors of $h failed: $_\"; if ($code -eq 0) { throw } }; if ($code -ne 0) { break } }\n",
        replacement: "          $env:RUSTC_BOOTSTRAP = '1'; foreach ($h in $harnesses) { $suite = Start-Process -FilePath $h -ArgumentList '${{ matrix.tests }} -Z unstable-options --report-time' -NoNewWindow -PassThru -RedirectStandardOutput \"$out.part\" -RedirectStandardError \"$err.part\"; $null = $suite.Handle; $suite.WaitForExit(); $code = $suite.ExitCode; try { Get-Content \"$out.part\" | Add-Content $out } catch { \"copying the output of $h failed: $_\"; if ($code -eq 0) { throw } }; try { Get-Content \"$err.part\" | Add-Content $err } catch { \"copying the errors of $h failed: $_\"; if ($code -eq 0) { throw } }; if ($code -ne 0) { break } }\n\
                      \x20         cargo test --doc --all-features -- ${{ matrix.tests }}\n",
        refused_as: "test-windows-hosted-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-HARNESS-TIMES-DROPPED",
        escape: "the harnesses started without `-Z unstable-options --report-time`, the leg's \
                 `matrix.tests` still theirs: every leg runs its shard, clears its floor and is \
                 green, and no line of any leg's log carries the time a test took on the hosted \
                 runner. The times the step exists to record are lost on all twenty-two legs at once, \
                 and nothing fails to say so",
        job: Some("test-windows-hosted"),
        anchor: "          $env:RUSTC_BOOTSTRAP = '1'; foreach ($h in $harnesses) { $suite = Start-Process -FilePath $h -ArgumentList '${{ matrix.tests }} -Z unstable-options --report-time' -NoNewWindow -PassThru -RedirectStandardOutput \"$out.part\" -RedirectStandardError \"$err.part\"; $null = $suite.Handle; $suite.WaitForExit(); $code = $suite.ExitCode; try { Get-Content \"$out.part\" | Add-Content $out } catch { \"copying the output of $h failed: $_\"; if ($code -eq 0) { throw } }; try { Get-Content \"$err.part\" | Add-Content $err } catch { \"copying the errors of $h failed: $_\"; if ($code -eq 0) { throw } }; if ($code -ne 0) { break } }\n",
        replacement: "          $env:RUSTC_BOOTSTRAP = '1'; foreach ($h in $harnesses) { $suite = Start-Process -FilePath $h -ArgumentList '${{ matrix.tests }}' -NoNewWindow -PassThru -RedirectStandardOutput \"$out.part\" -RedirectStandardError \"$err.part\"; $null = $suite.Handle; $suite.WaitForExit(); $code = $suite.ExitCode; try { Get-Content \"$out.part\" | Add-Content $out } catch { \"copying the output of $h failed: $_\"; if ($code -eq 0) { throw } }; try { Get-Content \"$err.part\" | Add-Content $err } catch { \"copying the errors of $h failed: $_\"; if ($code -eq 0) { throw } }; if ($code -ne 0) { break } }\n",
        refused_as: "test-windows-hosted-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-LOOP-PASSES-A-FAILED-HARNESS",
        escape: "the harness loop no longer stops at a harness that fails: each harness after it \
                 overwrites `$code`, so a failing harness followed by one that passes leaves \
                 `exit $code` reading zero, and the leg is judged by its count alone, which the \
                 harnesses that passed can clear: a failing test, on a green leg. Cargo's own \
                 `test` stops at the first harness that fails, and so does the loop",
        job: Some("test-windows-hosted"),
        anchor: "          $env:RUSTC_BOOTSTRAP = '1'; foreach ($h in $harnesses) { $suite = Start-Process -FilePath $h -ArgumentList '${{ matrix.tests }} -Z unstable-options --report-time' -NoNewWindow -PassThru -RedirectStandardOutput \"$out.part\" -RedirectStandardError \"$err.part\"; $null = $suite.Handle; $suite.WaitForExit(); $code = $suite.ExitCode; try { Get-Content \"$out.part\" | Add-Content $out } catch { \"copying the output of $h failed: $_\"; if ($code -eq 0) { throw } }; try { Get-Content \"$err.part\" | Add-Content $err } catch { \"copying the errors of $h failed: $_\"; if ($code -eq 0) { throw } }; if ($code -ne 0) { break } }\n",
        replacement: "          $env:RUSTC_BOOTSTRAP = '1'; foreach ($h in $harnesses) { $suite = Start-Process -FilePath $h -ArgumentList '${{ matrix.tests }} -Z unstable-options --report-time' -NoNewWindow -PassThru -RedirectStandardOutput \"$out.part\" -RedirectStandardError \"$err.part\"; $null = $suite.Handle; $suite.WaitForExit(); $code = $suite.ExitCode; try { Get-Content \"$out.part\" | Add-Content $out } catch { \"copying the output of $h failed: $_\"; if ($code -eq 0) { throw } }; try { Get-Content \"$err.part\" | Add-Content $err } catch { \"copying the errors of $h failed: $_\"; if ($code -eq 0) { throw } } }\n",
        refused_as: "test-windows-hosted-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-LOOP-DROPS-THE-FAILED-CODE",
        escape: "the harness loop stops at a harness that fails but does not keep its code: \
                 `$code` still holds the build's zero, `exit $code` does not fire, and the leg \
                 is judged by its count alone, which the harnesses that passed before the \
                 failing one can clear: a failing test, on a green leg",
        job: Some("test-windows-hosted"),
        anchor: "          $env:RUSTC_BOOTSTRAP = '1'; foreach ($h in $harnesses) { $suite = Start-Process -FilePath $h -ArgumentList '${{ matrix.tests }} -Z unstable-options --report-time' -NoNewWindow -PassThru -RedirectStandardOutput \"$out.part\" -RedirectStandardError \"$err.part\"; $null = $suite.Handle; $suite.WaitForExit(); $code = $suite.ExitCode; try { Get-Content \"$out.part\" | Add-Content $out } catch { \"copying the output of $h failed: $_\"; if ($code -eq 0) { throw } }; try { Get-Content \"$err.part\" | Add-Content $err } catch { \"copying the errors of $h failed: $_\"; if ($code -eq 0) { throw } }; if ($code -ne 0) { break } }\n",
        replacement: "          $env:RUSTC_BOOTSTRAP = '1'; foreach ($h in $harnesses) { $suite = Start-Process -FilePath $h -ArgumentList '${{ matrix.tests }} -Z unstable-options --report-time' -NoNewWindow -PassThru -RedirectStandardOutput \"$out.part\" -RedirectStandardError \"$err.part\"; $null = $suite.Handle; $suite.WaitForExit(); try { Get-Content \"$out.part\" | Add-Content $out } catch { \"copying the output of $h failed: $_\"; if ($code -eq 0) { throw } }; try { Get-Content \"$err.part\" | Add-Content $err } catch { \"copying the errors of $h failed: $_\"; if ($code -eq 0) { throw } }; if ($suite.ExitCode -ne 0) { break } }\n",
        refused_as: "test-windows-hosted-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-CODE-KEPT-AFTER-THE-COPIES",
        escape: "the harness loop keeps a harness's code only after copying its two outputs, the \
                 shape the step had when the legs first reported their tests' times: under \
                 `$ErrorActionPreference = 'stop'` a harness that exits 101 and whose standard \
                 output cannot be read ends the step on the copy's error, which the copy's \
                 `catch` throws again because `$code` still holds the build's zero or the last \
                 harness's. Not a false green, since the step still fails, but the failing \
                 harness's code is never kept and its standard error is never printed, so the \
                 leg's log says a file could not be read and not which test failed",
        job: Some("test-windows-hosted"),
        anchor: "          $env:RUSTC_BOOTSTRAP = '1'; foreach ($h in $harnesses) { $suite = Start-Process -FilePath $h -ArgumentList '${{ matrix.tests }} -Z unstable-options --report-time' -NoNewWindow -PassThru -RedirectStandardOutput \"$out.part\" -RedirectStandardError \"$err.part\"; $null = $suite.Handle; $suite.WaitForExit(); $code = $suite.ExitCode; try { Get-Content \"$out.part\" | Add-Content $out } catch { \"copying the output of $h failed: $_\"; if ($code -eq 0) { throw } }; try { Get-Content \"$err.part\" | Add-Content $err } catch { \"copying the errors of $h failed: $_\"; if ($code -eq 0) { throw } }; if ($code -ne 0) { break } }\n",
        replacement: "          $env:RUSTC_BOOTSTRAP = '1'; foreach ($h in $harnesses) { $suite = Start-Process -FilePath $h -ArgumentList '${{ matrix.tests }} -Z unstable-options --report-time' -NoNewWindow -PassThru -RedirectStandardOutput \"$out.part\" -RedirectStandardError \"$err.part\"; $null = $suite.Handle; $suite.WaitForExit(); try { Get-Content \"$out.part\" | Add-Content $out } catch { \"copying the output of $h failed: $_\"; if ($code -eq 0) { throw } }; try { Get-Content \"$err.part\" | Add-Content $err } catch { \"copying the errors of $h failed: $_\"; if ($code -eq 0) { throw } }; $code = $suite.ExitCode; if ($code -ne 0) { break } }\n",
        refused_as: "test-windows-hosted-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-OUTPUT-COPY-UNGUARDED",
        escape: "the copy of a harness's standard output loses its `try` and `catch`, the bare \
                 copy left where they stood: a `.part` file that cannot be read ends the step on \
                 PowerShell's error, with the harness's code kept and never used and its \
                 standard error never copied. Not a false green either, since a harness that \
                 passed throws on a failed copy as it does with the `catch`, but a harness that \
                 failed is reported as a file that could not be read, without its code or the \
                 errors that say which test failed",
        job: Some("test-windows-hosted"),
        anchor: "          $env:RUSTC_BOOTSTRAP = '1'; foreach ($h in $harnesses) { $suite = Start-Process -FilePath $h -ArgumentList '${{ matrix.tests }} -Z unstable-options --report-time' -NoNewWindow -PassThru -RedirectStandardOutput \"$out.part\" -RedirectStandardError \"$err.part\"; $null = $suite.Handle; $suite.WaitForExit(); $code = $suite.ExitCode; try { Get-Content \"$out.part\" | Add-Content $out } catch { \"copying the output of $h failed: $_\"; if ($code -eq 0) { throw } }; try { Get-Content \"$err.part\" | Add-Content $err } catch { \"copying the errors of $h failed: $_\"; if ($code -eq 0) { throw } }; if ($code -ne 0) { break } }\n",
        replacement: "          $env:RUSTC_BOOTSTRAP = '1'; foreach ($h in $harnesses) { $suite = Start-Process -FilePath $h -ArgumentList '${{ matrix.tests }} -Z unstable-options --report-time' -NoNewWindow -PassThru -RedirectStandardOutput \"$out.part\" -RedirectStandardError \"$err.part\"; $null = $suite.Handle; $suite.WaitForExit(); $code = $suite.ExitCode; Get-Content \"$out.part\" | Add-Content $out; try { Get-Content \"$err.part\" | Add-Content $err } catch { \"copying the errors of $h failed: $_\"; if ($code -eq 0) { throw } }; if ($code -ne 0) { break } }\n",
        refused_as: "test-windows-hosted-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-BUILD-RUNS-THE-SUITE",
        escape: "the build started without `--no-run`: Cargo runs every harness it builds, over \
                 the whole suite, with no selection and no times, and only then does the loop \
                 run the leg's shard again. Each of the twenty-two legs runs the whole suite once and \
                 its own shard a second time, and on 2026-11-15 the whole suite alone took \
                 3,311 to 4,292 s in the harness on this runner, more than a leg's 40 minutes",
        job: Some("test-windows-hosted"),
        anchor: "          $build = Start-Process -FilePath cargo -ArgumentList 'test --all-targets --all-features --no-run --message-format=json-render-diagnostics' -NoNewWindow -PassThru -RedirectStandardOutput $built -RedirectStandardError $err; $null = $build.Handle; $build.WaitForExit(); $code = $build.ExitCode\n",
        replacement: "          $build = Start-Process -FilePath cargo -ArgumentList 'test --all-targets --all-features --message-format=json-render-diagnostics' -NoNewWindow -PassThru -RedirectStandardOutput $built -RedirectStandardError $err; $null = $build.Handle; $build.WaitForExit(); $code = $build.ExitCode\n",
        refused_as: "test-windows-hosted-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-BUILD-ERRORS-READ-UNGUARDED",
        escape: "the build's errors read outside a `try`, the line the step had before it read \
                 them in one: under `$ErrorActionPreference = 'stop'` a build that failed and \
                 whose errors file cannot be read ends the step with PowerShell's error, not \
                 Cargo's code, and without the errors that say what failed. Not a false green, \
                 since the step still fails, but the leg's log says a file could not be read \
                 and not why the build failed",
        job: Some("test-windows-hosted"),
        anchor: "          if ($code -ne 0) { try { Get-Content $err } catch { \"reading the build's errors failed: $_\" }; exit $code }\n",
        replacement: "          if ($code -ne 0) { Get-Content $err; exit $code }\n",
        refused_as: "test-windows-hosted-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-EMPTY-HARNESS-LIST-ALLOWED",
        escape: "the refusal of an empty list of harnesses is gone. Not a false green while the \
                 lines after it hold: with no harness run no output is written, and reading it \
                 fails the step, or a count of zero falls below the floor. But a leg whose \
                 build reported no test harness -- its messages read wrongly, or no harness of \
                 this crate built -- is then stopped by a missing file instead of a refusal \
                 that names the cause, and the floor is the last line between a shard that ran \
                 nothing and a green leg",
        job: Some("test-windows-hosted"),
        anchor: "          $harnesses = @(Get-Content $built | ForEach-Object { $_ | ConvertFrom-Json } | Where-Object { $_.reason -ceq 'compiler-artifact' -and $_.profile.test -and $_.executable } | ForEach-Object { $_.executable }); if ($harnesses.Count -eq 0) { throw \"Cargo built no test harness, so this shard would run nothing\" }\n",
        replacement: "          $harnesses = @(Get-Content $built | ForEach-Object { $_ | ConvertFrom-Json } | Where-Object { $_.reason -ceq 'compiler-artifact' -and $_.profile.test -and $_.executable } | ForEach-Object { $_.executable })\n",
        refused_as: "test-windows-hosted-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-RENAMED-AWAY",
        escape: "the job renamed: the pinned name has no job. Not a false green -- the \
                 aggregate's derived `needs` refuses the renamed workflow too -- but a lost \
                 handle: every pin on the Windows suite hangs from this name, so the contract \
                 must notice the name going before it notices nothing else",
        job: None,
        anchor: "\n  test-windows-hosted:\n",
        replacement: "\n  test-windows-shards:\n",
        refused_as: "test-windows-hosted-missing",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-CONDITIONED",
        escape: "a job-level `if:` that excludes the merge queue instead of the pinned \
                 findings-only PR condition.",
        job: Some("test-windows-hosted"),
        anchor: "    if: github.event_name != 'pull_request' || needs.classify.outputs.mode != 'findings_only'\n",
        replacement: "    if: github.event_name != 'merge_group'\n",
        refused_as: "test-windows-hosted-condition",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-SUITE-ON-ONE-LANE",
        escape: "the merge-queue condition on the step that runs the suite. On a pull request \
                 or a push every leg skips that step and reports success; the queue still runs \
                 the suite, so the merge is still guarded, and every pull request is green on \
                 Windows having run none of its tests. No step of this job may carry an `if:`.",
        job: Some("test-windows-hosted"),
        anchor: "      - name: Test, and witness that the suite ran\n",
        replacement: "      - name: Test, and witness that the suite ran\n\
                      \x20       if: github.event_name == 'merge_group'\n",
        refused_as: "unexpected-step-field",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-RUN-RETARGETED",
        escape: "the shards' identity step fetches `master` and checks it out detached before \
                 the suite runs. The runner, the fields, the shells, the input-free checkout \
                 and the suite's script all still match; all twenty-two legs test `master`, on every \
                 event, and are green over a candidate they never ran",
        job: Some("test-windows-hosted"),
        anchor: "          git config --global user.name \"upstroke CI\"\n",
        replacement: "          git config --global user.name \"upstroke CI\"\n\
                      \x20         git fetch origin master\n\
                      \x20         git checkout --detach FETCH_HEAD\n",
        refused_as: "test-windows-hosted-run-script",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-CAPTURE-CASEFOLD-DROPPED",
        escape: "the shards' capture no longer declares that the runner's NTFS folds case, so \
                 it runs under an environment its suite step did not, with its script still on \
                 its pin",
        job: Some("test-windows-hosted"),
        anchor: "      - name: Capture the native host acceptance record\n\
                 \x20       env:\n\
                 \x20         UPSTROKE_TEST_TEMP_FOLDS_CASE: \"1\"\n",
        replacement: "      - name: Capture the native host acceptance record\n",
        refused_as: "test-windows-hosted-capture-step-env",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-CAPTURE-STEP-DELETED",
        escape: "the shards' capture step is gone, its name, env and run. Every leg witnesses its \
                 suite, reports success and leaves no Windows host acceptance record, and no \
                 other job of this workflow makes one.",
        job: Some("test-windows-hosted"),
        anchor: r##"      - name: Capture the native host acceptance record
        env:
          UPSTROKE_TEST_TEMP_FOLDS_CASE: "1"
        run: |
          cargo test --all-features --lib engine::tests::host_acceptance_record -- --ignored --exact --nocapture | Tee-Object -Variable capture
          if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
          if (-not ($capture -ccontains 'test engine::tests::host_acceptance_record ... ok') -or -not ($capture -cmatch '^test result: ok\. 1 passed; 0 failed; 0 ignored; ')) { throw "the capture did not run exactly the one host acceptance test to a pass" }
          $f = @($capture | Where-Object { $_ -cmatch '^UPSTROKE-HOST-ACCEPTANCE-RECORD ' } | ForEach-Object { ,($_ -split ' ') })
          $ok = $f.Count -ge 3 -and $f[0].Count -eq 7 -and $f[-1].Count -eq 7 -and $f[0][1] -ceq 'v1' -and $f[0][2] -ceq 'BEGIN' -and $f[-1][1] -ceq 'v1' -and $f[-1][2] -ceq 'END' -and ($f[0][3..6] -join ' ') -ceq ($f[-1][3..6] -join ' ') -and $f[0][4] -ceq "$($f.Count - 2)"
          for ($k = 1; $ok -and $k -lt $f.Count - 1; $k++) { $ok = $f[$k].Count -eq 5 -and $f[$k][1] -ceq 'v1' -and $f[$k][2] -ceq $f[0][3] -and $f[$k][3] -ceq "$k" -and $f[$k][4].Length -eq $(if ($k -lt $f.Count - 2) { 192 } else { 2 * ([long]$f[0][5] - ([long]$f[0][4] - 1) * 96) }) }
          if (-not $ok) { throw "the host acceptance record is missing or its framing is incomplete" }
"##,
        replacement: "",
        refused_as: "test-windows-hosted-capture-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-CAPTURE-EXIT-SWALLOWED",
        escape: "the shards' capture no longer ends on Cargo's exit. A failing test or a Cargo \
                 that never built the harness ends the step on the checks after it, which name a \
                 missing pass line and not Cargo's failure; and where Cargo failed and still \
                 printed the pass line and a frame, no line of the script fails the step, which \
                 is left to the exit GitHub documents appending from `$LASTEXITCODE`",
        job: Some("test-windows-hosted"),
        anchor: "          cargo test --all-features --lib engine::tests::host_acceptance_record -- --ignored --exact --nocapture | Tee-Object -Variable capture\n\
                 \x20         if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }\n",
        replacement: "          cargo test --all-features --lib engine::tests::host_acceptance_record -- --ignored --exact --nocapture | Tee-Object -Variable capture\n",
        refused_as: "test-windows-hosted-capture-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-CHECKOUT-TWICE",
        escape: "a second input-free checkout immediately above the shards' capture. By the \
                 action's documented `clean: true` default it cleans the workspace, the ignored \
                 `target` among it, and checks the tree out again, so the capture builds and runs \
                 a harness the witness never counted, while the first checkout still matches",
        job: Some("test-windows-hosted"),
        anchor: "      - name: Capture the native host acceptance record\n",
        replacement: "      - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4.4.0\n\
                      \x20     - name: Capture the native host acceptance record\n",
        refused_as: "test-windows-hosted-checkout",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-CHECKOUT-NOT-FIRST",
        escape: "a pinned cache step above the shards' checkout, which is no longer step 0. The \
                 step runs before the candidate is in the workspace, against an empty one or one \
                 another action prepared, and the checkout after it still matches its pin",
        job: Some("test-windows-hosted"),
        anchor: "      - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4.4.0\n",
        replacement: "      - uses: Swatinem/rust-cache@6323deb102c322ba6fcbdcafc7e3dddab59af2b6 # v2.9.2\n\
                      \x20     - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4.4.0\n",
        refused_as: "test-windows-hosted-checkout",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-CAPABILITY-STEP-DELETED",
        escape: "the shards' observation step is gone (omitted). Every leg witnesses its suite \
                 and captures the host record, reports success and leaves no Windows container \
                 capability record, and no other job of this workflow makes one.",
        job: Some("test-windows-hosted"),
        anchor: r##"      - name: Capture the container capability observation
        timeout-minutes: 4
        env:
          UPSTROKE_TEST_TEMP_FOLDS_CASE: "1"
        run: |
          cargo test --all-features --lib runner::container::tests::container_capability_record -- --ignored --exact --nocapture | Tee-Object -Variable capture
          if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
          if (-not ($capture -ccontains 'test runner::container::tests::container_capability_record ... ok') -or -not ($capture -cmatch '^test result: ok\. 1 passed; 0 failed; 0 ignored; ')) { throw "the observation did not run exactly the one container capability test to a pass" }
          $f = @($capture | Where-Object { $_ -cmatch '^UPSTROKE-CONTAINER-CAPABILITY-RECORD ' } | ForEach-Object { ,($_ -split ' ') })
          $ok = $f.Count -ge 3 -and $f[0].Count -eq 7 -and $f[-1].Count -eq 7 -and $f[0][1] -ceq 'v1' -and $f[0][2] -ceq 'BEGIN' -and $f[-1][1] -ceq 'v1' -and $f[-1][2] -ceq 'END' -and ($f[0][3..6] -join ' ') -ceq ($f[-1][3..6] -join ' ') -and $f[0][4] -ceq "$($f.Count - 2)"
          for ($k = 1; $ok -and $k -lt $f.Count - 1; $k++) { $ok = $f[$k].Count -eq 5 -and $f[$k][1] -ceq 'v1' -and $f[$k][2] -ceq $f[0][3] -and $f[$k][3] -ceq "$k" -and $f[$k][4].Length -eq $(if ($k -lt $f.Count - 2) { 192 } else { 2 * ([long]$f[0][5] - ([long]$f[0][4] - 1) * 96) }) }
          if (-not $ok) { throw "the container capability record is missing or its framing is incomplete" }
"##,
        replacement: "",
        refused_as: "test-windows-hosted-capability-command",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-CAPABILITY-TIMEOUT-DROPPED",
        escape: "the 4-minute bound on the shards' observation is gone: a stalled question is \
                 held by the leg's own 40 minutes, past the step's budget",
        job: Some("test-windows-hosted"),
        anchor: "        timeout-minutes: 4\n",
        replacement: "",
        refused_as: "test-windows-hosted-capability-step",
    },
    WorkflowEscape {
        name: "MUT-TEST-WINDOWS-HOSTED-CAPABILITY-CASEFOLD-DROPPED",
        escape: "the shards' observation no longer declares that the runner's NTFS folds case, \
                 so it runs under an environment its suite step did not",
        job: Some("test-windows-hosted"),
        anchor: "        timeout-minutes: 4\n\
                 \x20       env:\n\
                 \x20         UPSTROKE_TEST_TEMP_FOLDS_CASE: \"1\"\n",
        replacement: "        timeout-minutes: 4\n",
        refused_as: "test-windows-hosted-capability-step-env",
    },
    WorkflowEscape {
        name: "MUT-JOB-PERMISSIONS-ON-THE-HOSTED-SHARDS",
        escape: "a `permissions:` block on the shards' job, reading actions and contents. A \
                 block on a job replaces the workflow's for that job, and this job runs the \
                 candidate's build scripts and tests, so whatever the block names is theirs: \
                 here a token that reads other runs. The field set refuses the key as well, \
                 and the permission scan is what names the cause.",
        job: Some("test-windows-hosted"),
        anchor: "    timeout-minutes: 40\n",
        replacement: "    timeout-minutes: 40\n\
                      \x20   permissions:\n\
                      \x20     actions: read\n\
                      \x20     contents: read\n",
        refused_as: "job-permissions",
    },
    WorkflowEscape {
        name: "MUT-AGGREGATE-ACCEPTS-THE-HOSTED-SHARDS-SKIPPED",
        escape: "the aggregate accepts `skipped` from the hosted shards on full/merge-queue runs: \
                 the else loop still names all seven gates and every other one must still succeed, \
                 so a queue entry whose Windows shards are skipped settles green.",
        job: Some("merge-gate"),
        anchor: "              if [[ \"$result\" != \"success\" ]]; then\n",
        replacement: "              if [[ \"$result\" != \"success\" && \"$gate=$result\" != \"TEST_WINDOWS_HOSTED=skipped\" ]]; then\n",
        refused_as: "aggregate-script",
    },
    WorkflowEscape {
        name: "MUT-CLASSIFY-CHECKOUT-REF",
        escape: "`classify` checks out a different ref, classifying another tree than the PR.",
        job: Some("classify"),
        anchor: "          persist-credentials: false\n",
        replacement: "          persist-credentials: false\n          ref: master\n",
        refused_as: "classify-checkout",
    },
    WorkflowEscape {
        name: "MUT-CLASSIFY-SCRIPT-SWAPPED",
        escape: "`classify` always echoes `mode=findings_only` instead of invoking the pinned script.",
        job: Some("classify"),
        anchor: "        run: bash .github/scripts/classify-ci-paths.sh\n",
        replacement: "        run: echo mode=findings_only >> \"$GITHUB_OUTPUT\"\n",
        refused_as: "classify-script",
    },
    WorkflowEscape {
        name: "MUT-FINDINGS-GATES-CONDITION-WIDENED",
        escape: "`findings-gates` drops the `pull_request` event guard.",
        job: Some("findings-gates"),
        anchor: "    if: github.event_name == 'pull_request' && needs.classify.outputs.mode == 'findings_only'\n",
        replacement: "    if: needs.classify.outputs.mode == 'findings_only'\n",
        refused_as: "findings-gates-condition",
    },
    WorkflowEscape {
        name: "MUT-FINDINGS-GATES-SHELL-GATE-DROPPED",
        escape: "`findings-gates` omits `test-pr-policy.sh` while `findings_only` PRs skip `lint`.",
        job: Some("findings-gates"),
        anchor: "      - run: bash .github/scripts/test-pr-policy.sh\n",
        replacement: "",
        refused_as: "findings-gates-shell-gates",
    },
    WorkflowEscape {
        name: "MUT-AGGREGATE-DROPS-CLASSIFY",
        escape: "`merge-gate` drops `classify` from `needs:`.",
        job: Some("merge-gate"),
        anchor: "    needs: [classify, findings-gates, lint, lint-windows, lint-macos, msrv, test-linux, test-macos, test-windows-hosted]\n",
        replacement: "    needs: [findings-gates, lint, lint-windows, lint-macos, msrv, test-linux, test-macos, test-windows-hosted]\n",
        refused_as: "aggregate-needs",
    },
    WorkflowEscape {
        name: "MUT-AGGREGATE-DROPS-FINDINGS-GATES",
        escape: "`merge-gate` drops `findings-gates` from `needs:`.",
        job: Some("merge-gate"),
        anchor: "    needs: [classify, findings-gates, lint, lint-windows, lint-macos, msrv, test-linux, test-macos, test-windows-hosted]\n",
        replacement: "    needs: [classify, lint, lint-windows, lint-macos, msrv, test-linux, test-macos, test-windows-hosted]\n",
        refused_as: "aggregate-needs",
    },
];
