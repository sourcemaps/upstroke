---
id: PR478-SHORT-WARNINGS-REBUILD-ROUTING-GLOBS
severity: P3
disposition: deferred
category: performance
pr: 478
reviewed_sha: 7ffc78c0dbc25bac9e8239f6c05ec2e6f8d33997
location: src/config.rs:653
provenance: fix_regression
first_bad: 38ac5d1273cfb8842bce65647fefbef2040e4719
guard: the change that records each warning's whole-key comparison text at the shown pass, so no second interpretation is needed
---

# When both settings files warn, the comparison pass compiles the routing overrides' globs a second time

## Failure sequence

1. The machine-level file has a typo that warns, the repository file another, and the repository
   holds one `[[routing.overrides]]` entry.
2. Both shown passes warned, so the comparison pass runs (`src/config.rs:653`) and interprets the
   merged table again with each key named whole (line 656).
3. That interpretation builds the routing overrides' glob set (`src/config.rs:919`) a second time.
   The output is the same as on `b70ebb32`.

Raised by #478's third review pair, at `7ffc78c0` (the regression lens, P3 `performance`). First
bad `38ac5d12`, whose comparison pass interprets the merged table again on every layered load (its
`src/config.rs:671`); `723aefdb` added the `let compare` line, which runs that pass only when both
shown passes warned. Prior id `PR478-WARNING-FREE-SETTINGS-REINTERPRETED`, the
warning-free case, which that guard fixed. #478's ledger, merged with it as `d62550f1`, carries it
`deferred`, under ruling r207 (`~/selfhost-rulings-20261113/r207-pr478-merge-decision/decision.md:4-9`,
its exceptions, and lines 27 and 28, its first two points), exceptions (b) and (c). Ruling r207
reads it as r206's ruled cost rather than an open regression, and calls that reading its weakest
point (line 22); the ledger carries it `fix_regression`. The lane put a counter at the glob build
in `config::tests::a_warning_about_a_machine_level_key_names_the_machine_file_once`,
with a machine typo `fixx`, a repository typo `implment` and one override
(`~/selfhost-fix-unknown-key-20261204/cases/triage-3.json`, cases t3-globs-head and
t3-globs-master): one build on `b70ebb32`, the test ok
(`~/selfhost-fix-unknown-key-20261204/evidence/triage-t3/t3-globs-master.log:12`); two on
`7ffc78c0`, FAILED, "the repository override's glob set is compiled once"
(`~/selfhost-fix-unknown-key-20261204/evidence/triage-t3/t3-globs-head.log:10`,
`~/selfhost-fix-unknown-key-20261204/evidence/triage-t3/summary.txt`).

## What the change that takes this up should do

Record each warning's whole-key comparison text when the shown pass makes it, so that no second
interpretation is needed (the lens's proposal; a production change). Ruling r207 names one change
that does this for this id and `PR478-QUIET-REPARSE-GUARD-MISSES-EXTRA-PASSES`; with it, the
counter case builds the glob set once.
