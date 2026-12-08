---
id: PR467-LOG-ORDER-TEST-ACCEPTS-ID-SORT
severity: P3
disposition: deferred
category: correctness
pr: 467
reviewed_sha: 27b9079f6fbdcb606e4abd09300984ea4b7c48f1
location: src/engine/report/tests.rs:729
provenance: introduced_by_feature
first_bad: 915fe67bb1a048a0e9cfef979ce124eb7a9b1271
guard: a test-code change that appends records whose ids descend
---

# The log-order test passes a sort by amendment id

## Failure sequence

1. The projection sorts its records by amendment id.
2. The one two-record fixture appends ids that already ascend.
3. Its order assertions and the 13 other tests pass.

Reproduced by #467's lane on its head: with the sort, 14 passed (`g2-sort-only.log`); the reviewer's
`descending_amendment_ids_keep_log_order` with the sort fails (`g2-added-test-and-sort.log`) and
passes without it (`g2-added-test.log`). Raised by #467's second review pair at `27b9079f`: frontier
`https://github.com/sourcemaps/upstroke/pull/467#issuecomment-7319215545`, regression lens (PASS)
`https://github.com/sourcemaps/upstroke/pull/467#issuecomment-7319216268`; the lane's triage
`~/selfhost-amend-status-20261201/evidence/triage-2b/summary.txt`, with `SHA256SUMS`. #467 merged as
`ee38957d` on ruling r177's decision path, its ledger carrying the row `deferred`.

## On master

At `ee38957d` the fixture of `a_schema_4_report_lists_each_amendment_of_its_log_in_order` builds its
events at `src/engine/report/tests.rs:729`, with ids that ascend in log order.

## What the change that takes this up should do

Add a fixture whose appended ids descend, as the reviewer's
`descending_amendment_ids_keep_log_order` does. It is test code only.
