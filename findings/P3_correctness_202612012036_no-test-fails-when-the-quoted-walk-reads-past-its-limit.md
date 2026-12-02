---
id: PR467-QUOTED-WALK-REGRESSION-UNGUARDED
severity: P3
disposition: deferred
category: correctness
pr: 467
reviewed_sha: 27b9079f6fbdcb606e4abd09300984ea4b7c48f1
location: src/engine/report/tests.rs:575
provenance: introduced_by_feature
first_bad: 10532c9cf17c8df7433fc805a84d4d86054dabc5
guard: a test-code change that fails when the walk reads past the limit
---

# None of the 14 tests run fails when the quoted walk reads past its limit

## Failure sequence

1. The first-bad walk of `7368d2d5` is restored in `quoted`.
2. It reads the character after the limit before it stops.
3. The text it returns is the same, so the test the `PR467-QUOTED-SCAN-PAST-LIMIT` row names and the
   13 others the lane ran pass: 12 more of `engine::report::tests` and
   `engine::tests::status_and_the_run_end_report_list_the_amendment_a_resume_appended`.

Reproduced by #467's lane on its head: with the walk restored byte-equal to `7368d2d5`'s, 14 passed
and 4445 were filtered out (`g1-first-bad-walk.log`); the rest of the suite was not run with the
walk restored. Raised by #467's second review pair at `27b9079f`: frontier
`https://github.com/sourcemaps/upstroke/pull/467#issuecomment-7319215545`, regression lens (PASS)
`https://github.com/sourcemaps/upstroke/pull/467#issuecomment-7319216268`; the lane's triage
`~/selfhost-amend-status-20261201/evidence/triage-2b/summary.txt`, with `SHA256SUMS`. #467 merged as
`ee38957d` on ruling r177's decision path, its ledger carrying the row `deferred`.

## On master

`src/engine/report.rs` and its tests are the same at `ee38957d` as at `27b9079f`; the named test,
`a_recorded_text_is_cut_on_a_character_boundary_and_quoted_untrimmed`, is at
`src/engine/report/tests.rs:575` and checks only the returned text.

## What the change that takes this up should do

Add a test that fails when the walk reads past the limit (the reviewer's instrumented witness of
pair 1, made a test), and have the `PR467-QUOTED-SCAN-PAST-LIMIT` row name it. It is test code only.
