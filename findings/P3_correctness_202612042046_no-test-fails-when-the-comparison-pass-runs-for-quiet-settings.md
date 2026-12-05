---
id: PR478-QUIET-REPARSE-GUARD-MISSES-EXTRA-PASSES
severity: P3
disposition: deferred
category: correctness
pr: 478
reviewed_sha: 7ffc78c0dbc25bac9e8239f6c05ec2e6f8d33997
location: src/config.rs:653
provenance: fix_regression
first_bad: 723aefdbdd1998adf1f17314f5dbb7fcd7c4cf35
guard: the change of ruling r207 point 2 that records each warning's whole-key text at the shown pass, with a test counting the interpretations of a load whose shown passes give no warning
---

# No `config::` test fails when the comparison pass runs for settings that gave no warning

## Failure sequence

1. The guard `let compare` (`src/config.rs:653`) runs the comparison pass only when both shown
   passes warned. #478's ledger row `PR478-WARNING-FREE-SETTINGS-REINTERPRETED` (first bad
   `38ac5d12`) is `fixed` by it, added in `723aefdb`, with a control that turns the comparison off.
2. None of the 137 library tests the `config::` filter selects tests the other side: with the
   comparison forced on (`let compare = true;`), all 137 still pass, and 4441 were filtered out of
   that run.
3. A change that interprets warning-free settings again is not caught by those 137 tests. The lens
   counts four interpretations with the guard forced on, two on `b70ebb32` and on #478's head.

Raised by #478's third review pair, at `7ffc78c0` (the adversarial lens, P3 `correctness`). #478's
ledger, merged with it as `d62550f1`, carries it `deferred`, under ruling r207
(`~/selfhost-rulings-20261113/r207-pr478-merge-decision/decision.md:4-9`, its exceptions, and
lines 27 and 28, its first two points), exceptions (b) to (e); exception (e) sets aside, for this
id, `MAINTAINING.md:388-389` ("Every code defect fixed in the pull request gets a regression test
that fails on the first-bad shape"). The lane's mutation
(`~/selfhost-fix-unknown-key-20261204/cases/triage-3.json`, case t3-compare-true-head): `config::`
137 passed, 0 failed
(`~/selfhost-fix-unknown-key-20261204/evidence/triage-t3/t3-compare-true-head.log:148`).

## What the change that takes this up should do

In test code only: count the interpretations of a load whose shown passes give no warning and
assert two, so that forcing the comparison on fails. Ruling r207 names one change that does this
with `PR478-SHORT-WARNINGS-REBUILD-ROUTING-GLOBS`.
