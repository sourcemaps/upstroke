---
id: PR460-GUARD-INJECTS-OUTSIDE-MAIN
severity: P3
disposition: deferred
category: correctness
pr: 460
reviewed_sha: f8d76369a2be90390c085659ccdc45cb16c5ccce
location: src/main.rs:1318
provenance: introduced_by_feature
first_bad: 5919da614a3e882964dcd9ccbdfbf533fba7c54b
guard: the test-only change that bounds the injection's anchor to main's body
---

# The error-print guard injects its raw print outside main

## Failure sequence

1. An edit before `main` adds an `Err(error) =>` arm (a `?` in `containment::establish` written as
   a `match`).
2. The test's injection replaces that first arm, not the one in `main`.
3. The guard reports that a raw print in `main` went unseen, and the suite fails, 16 passed and 1
   failed, with `main` unchanged; master's suite, which has no such guard, passes under the same
   edit, 13 passed.

Reproduced by #460's lane (cases B-head and B-master). A false failure only: no output of the
binary changes. Raised by #460's second review pair at `f8d76369`,
`https://github.com/sourcemaps/upstroke/pull/460#issuecomment-7303518517` and
`https://github.com/sourcemaps/upstroke/pull/460#issuecomment-7303518916` (frontier, regression
lens); the lane's runs in scratch worktrees,
`~/selfhost-errline-20261201/evidence/review-f8d7636/repro/summary.txt` (with `SHA256SUMS` in its
directory). #460's ledger, merged with it as `0b414313`, carries it `deferred`.

## On master

At `ee38957d`, `main_prints_an_error_only_through_error_text` injects with `source.replacen(` on
the first `        Err(error) => {` in the file (`src/main.rs:1318-1320`).

## What the change that takes this up should do

Bound the injection's anchor to `main`'s body, so that an arm elsewhere in the file cannot take it.
It is test code only.
