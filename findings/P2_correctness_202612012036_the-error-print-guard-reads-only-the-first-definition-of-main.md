---
id: PR460-FIRST-MAIN-ONLY
severity: P2
disposition: deferred
category: correctness
pr: 460
reviewed_sha: f8d76369a2be90390c085659ccdc45cb16c5ccce
location: src/main.rs:1273
provenance: introduced_by_feature
first_bad: 5919da614a3e882964dcd9ccbdfbf533fba7c54b
guard: the test-only change that holds main to one definition, or checks each definition
---

# The error-print guard reads only the first definition of main

## Failure sequence

1. `main` is split into a `#[cfg(windows)]` and a `#[cfg(not(windows))]` definition, and the second
   also prints the error.
2. The guard's helper reads only the first `fn main`, and every binary test passes, 17 of 17.
3. The built binary prints the error twice.

Reproduced by #460's lane (cases A in the summary); master under the same edit prints it twice as
well. Raised by #460's second review pair at `f8d76369`,
`https://github.com/sourcemaps/upstroke/pull/460#issuecomment-7303518517` and
`https://github.com/sourcemaps/upstroke/pull/460#issuecomment-7303518916` (frontier, regression
lens); the lane's runs in scratch worktrees,
`~/selfhost-errline-20261201/evidence/review-f8d7636/repro/summary.txt` (with `SHA256SUMS` in its
directory). #460's ledger, merged with it as `0b414313`, carries it `deferred`. The regression lens
raised the same defect as `PR460-GUARD-SKIPS-PLATFORM-MAIN` (P3), which the ledger carries as this
finding's alias; this file records both. The frontier graded it P2, which #460's ledger row keeps;
ruling r167 adopted the regression lens's P3
(`~/selfhost-rulings-20261113/r167-pr460-merge-decision/decision.md:24`).

## On master

`src/main.rs` is the same at `ee38957d` as at `f8d76369`: `main_error_print` (`:1270-1273`) finds
the first `fn main() -> ExitCode {` and reads that body only; `main` is at `:248`.

## What the change that takes this up should do

Hold `main` to one definition in the production code, or check each definition, so that a second
definition that prints the error fails the guard. It is test code only.
