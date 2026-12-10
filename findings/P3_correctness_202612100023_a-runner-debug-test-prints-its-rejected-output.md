---
id: PR498-DEBUG-TEST-LOGS-REJECTED-OUTPUT
severity: P3
disposition: deferred
category: correctness
pr: 498
reviewed_sha: 1530350564be326aa20e62f36f08cd012e954520
location: src/runner/host/environment.rs:709
provenance: fix_regression
first_bad: 1530350564be326aa20e62f36f08cd012e954520
guard: the change that turns both assert_eq! calls in runner::host::environment::tests::runner_debug_counts_inherited_entries_without_names_or_values into assert!(left == right, <the same fixed message>), checked by three replays covering two distinct edits; the frontier's pretty mutation still fails it and logs none of the three fixture values, and neither compact objects replay logs the repository path
---

# A runner Debug test prints its rejected output

## Failure sequence

Test-only diagnostic: no production line is involved. #498 merged at master `83a04d8c` on 2026-12-09
at 23:55:50Z with this row deferred under ruling r264's exception (1); under its exception (2), the
driver files both outstanding rows in the next findings pull request (both exceptions are on
`~/selfhost-rulings-20261113/r264-pr498-final-merge-decision/decision.md:6`). This file is the
record of one of those rows. The source line numbers in the failure sequence refer to #498's
reviewed head `15303505`, the commit of r4's t-layout task; the test is at the same lines on master
`83a04d8c`.

1. The test
   `runner::host::environment::tests::runner_debug_counts_inherited_entries_without_names_or_values`
   (`src/runner/host/environment.rs:659`) builds a `HostRunner` from an environment the fixture
   supplies (`:686-692`), with zero and then three inherited entries (`:685`), and formats it in
   both layouts (`:695-696`).
2. It compares each layout with its whole expected text: the compact form with `assert_eq!` at
   `:699`, the pretty form with `assert_eq!` at `:709`. Both detect a mismatch, as they should.
3. On a mismatch, `assert_eq!` prints both operands, `left` and `right`, after its fixed message in
   the panic output. When the formatter under test shows the supplied base, the failed test's log
   holds the fixture's values: the test rejects that output and then prints it.
4. `first_bad` is `15303505`, which added both whole-string comparisons. The merge base `0b6dac9a`
   has no such test, and at the head before it, `29c54529`, the same mutation failed the test with
   zero fixture values in its log (below).

## Archived evidence

The frontier reviewer's witness, kept in the lane's kit outside the repository, is the directory
`~/selfhost-host-debug-20261209/evidence/review-1530350/frontier/witness/PR498-DEBUG-TEST-LOGS-REJECTED-OUTPUT/`.
Its patch, `files/src/runner/host.rs.diff` there, adds a branch to `HostRunner`'s `fmt` that, for
pretty output and a nonempty supplied base, formats that base in a field. The exact approved command
is the one line of
`~/selfhost-host-debug-20261209/evidence/review-1530350/frontier/witness/PR498-DEBUG-TEST-LOGS-REJECTED-OUTPUT/command.txt`:

```bash
upstroke-build cargo test --locked --offline --lib --profile review --config 'profile.review.inherits="test"' --config 'target.x86_64-unknown-linux-gnu.runner = ["env", "-i", "TMPDIR=/tmp"]' runner::host::environment::tests::runner_debug_counts_inherited_entries_without_names_or_values -- --exact
```

Its cargo runner, `env -i TMPDIR=/tmp`, gave the test process an empty environment plus `TMPDIR` set
to the absolute `/tmp`.

The lane's driver applied the patch in a scratch tree and ran the command on three revisions, which
finished between 23:11:49Z and 23:13:20Z on 2026-12-09. The logs are in
`~/selfhost-host-debug-20261209/evidence/r4-driver5/triage-diagnostic/`, whose `summary.txt` gives
each revision's return code and how many of the three fixture values its log holds:

- Master `0b6dac9affe5fe0e8e3a6cf0bb55b40c392f8559`, `master.log` (SHA-256
  `04f589c9f451a30018fb24e12f7fd5d86827d2f95a46e50a7a5c0373ea72367d`): selected zero tests and
  exited 0 (line 6, `running 0 tests`).
- Prior head `29c54529c823baae7ac35c6104e6f9fa189ce512`, `prior.log` (SHA-256
  `61f2050adc74f29534ff47e9becae7f424f6500b6b8a1b75f3f9fb011dcf8d04`): the test failed, exit 101,
  and the log holds zero of the three fixture values.
- Reviewed head `1530350564be326aa20e62f36f08cd012e954520`, `head.log` (SHA-256
  `556273ca6d7fd8791f96d6371dcac92130607a4d6ade1162572432980f056110`): the test failed, exit 101, at
  `src/runner/host/environment.rs:709:13` (line 13), and its `left` operand (line 15) holds all
  three fixture values.

The compact assertion copies its operands the same way. The lane's two compact objects controls, the
frontier's and the regression lens's, are two runs of one edit. Each patch adds a top-level `objects`
field to the runner's formatter (`HostRunner`'s `fmt`); it restores no earlier top-level field. The
two patches are byte-identical, and the two logs record the same command (line 5). The runs were
separate, started at 22:09:30Z and 22:10:17Z on 2026-12-09 (line 4). On the reviewed head each
failed the test at `src/runner/host/environment.rs:699:13` (line 16), and each log's `left` operand
(line 18) holds the synthetic repository path. The receipts, rc 101 (line 30), are
`~/selfhost-host-debug-20261209/evidence/controls-r4/frontier-objects.log` and
`regression-objects.log` there, each beside its patch, `frontier-objects.diff` and
`regression-objects.diff`.

Raised as P3 by the frontier lens of #498's third review pair at `15303505`, with no security label
([frontier verdict](https://github.com/sourcemaps/upstroke/pull/498#issuecomment-7568916974)); the
regression lens passed with no findings. The lane's driver ran the mutation on all three revisions,
and only the reviewed head logged the three synthetic fixture values: the previous head failed
without logging them, and master selected zero matching tests
(`~/selfhost-host-debug-20261209/evidence/triage-pair3.md:7`). Ruling r264 holds it test-only: the
values in the log are the fixture's literals, and no inherited value can reach it (r264's
`decision.md:26`).

## What the change that takes this up should do

Ruling r264's step 1 names it (`decision.md:34`). In this one test only, change both `assert_eq!`
calls (`src/runner/host/environment.rs:699` and `:709` at `15303505`) to
`assert!(left == right, <the same fixed message>)`, each call keeping its present fixed message,
so that each layout is still compared as a whole string and a mismatch prints neither operand.

Then make the three replays above against the changed test, covering two distinct edits (both
compact replays apply the same patch):

1. The frontier's pretty mutation, run by `command.txt`'s command, still fails the test, and its log
   holds none of the three fixture values.
2. The frontier's compact objects replay does not log the repository path.
3. The regression lens's compact objects replay does not log the repository path.
