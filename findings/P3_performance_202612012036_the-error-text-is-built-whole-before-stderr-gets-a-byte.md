---
id: PR460-ERROR-BUFFERING
severity: P3
disposition: deferred
category: performance
pr: 460
reviewed_sha: f8d76369a2be90390c085659ccdc45cb16c5ccce
location: src/main.rs:260
provenance: introduced_by_feature
first_bad: 5919da614a3e882964dcd9ccbdfbf533fba7c54b
guard: a production change that writes the error line by line, which needs a ruling to move the signature r163 pinned
---

# The error text is built whole before stderr gets a byte

## Failure sequence

1. `validate` fails on a plan naming 8,192 unknown dependencies.
2. `error_text` holds `{error:#}` and builds the whole output as a second string before stderr gets
   a byte.
3. Peak resident memory is higher than master's, by a median of 768 KiB over three runs; both print
   8,193 lines.

Measured by #460's lane (case D: master 20,480 to 21,248 KiB, the head 20,992 to 21,504 KiB). A
cost, not a failure: nothing fails on either tree. Raised by #460's second review pair at
`f8d76369`, `https://github.com/sourcemaps/upstroke/pull/460#issuecomment-7303518517` and
`https://github.com/sourcemaps/upstroke/pull/460#issuecomment-7303518916` (frontier, regression
lens); the lane's runs in scratch worktrees,
`~/selfhost-errline-20261201/evidence/review-f8d7636/repro/summary.txt` (with `SHA256SUMS` in its
directory). #460's ledger, merged with it as `0b414313`, carries it `deferred`.

## On master

At `ee38957d`, `error_text` (`src/main.rs:258`) returns one `String`, and `main` prints it with one
`eprintln!` (`:252`).

## What the change that takes this up should do

Write the error line by line from `error_text` and `main`. Returning one `String` is the signature
ruling r163's continuation 1 pinned, so the change needs a ruling to move that pin. No test pins
the cost.
