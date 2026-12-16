---
id: PR460-LINE-BOUNDARIES
severity: P3
disposition: deferred
category: correctness
pr: 460
reviewed_sha: f8d76369a2be90390c085659ccdc45cb16c5ccce
location: src/main.rs:1235
provenance: introduced_by_feature
first_bad: 5919da614a3e882964dcd9ccbdfbf533fba7c54b
guard: the test-only change that adds a case with a CR LF and a final line feed
---

# No error-text test holds a CR LF or a final line feed

## Failure sequence

1. `error_text`'s `split('\n')` becomes `lines()`.
2. Every binary test passes, 17 of 17, as no test error holds a CR LF or a final line feed.
3. Such an error's printed lines could change unseen.

Reproduced by #460's lane (cases C1 to C4): the regression lens's one added test fails the change
and passes on the head. The head prints such an error indented and free of controls; master printed
it raw. Raised by #460's second review pair at `f8d76369`,
`https://github.com/sourcemaps/upstroke/pull/460#issuecomment-7303518517` and
`https://github.com/sourcemaps/upstroke/pull/460#issuecomment-7303518916` (frontier, regression
lens); the lane's runs in scratch worktrees,
`~/selfhost-errline-20261201/evidence/review-f8d7636/repro/summary.txt` (with `SHA256SUMS` in its
directory). #460's ledger, merged with it as `0b414313`, carries it `deferred`.

## On master

At `ee38957d`, `error_text` splits on `'\n'` (`src/main.rs:260`) and its test
`every_line_of_an_error_after_its_first_is_indented` (`:1235`) has no CR LF or final line feed.

## What the change that takes this up should do

Add the regression lens's case: an error holding a CR LF and ending in a line feed, whose printed
lines are pinned. It is test code only.
