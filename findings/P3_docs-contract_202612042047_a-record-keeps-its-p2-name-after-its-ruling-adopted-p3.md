---
id: PR469-ADJUDICATED-GRADES
severity: P3
disposition: deferred
category: docs-contract
pr: 469
reviewed_sha: 683cc965d33d8eff25a09342f550765a452b7f10
location: findings/P2_correctness_202612012036_the-error-print-guard-reads-only-the-first-definition-of-main.md:3
provenance: introduced_by_feature
first_bad: 10ff8f5f34bf03cb19c5dad0aa35f917adcef964
guard: the change that renames the PR460-FIRST-MAIN-ONLY record to its P3 name with severity P3, keeping the frontier's P2 sentence as the review's history; a rename an engine worker cannot make
---

# A record keeps its P2 name after its ruling adopted P3

## Failure sequence

1. The fifth findings pull request, #469, filed two records whose merge rulings had adopted the
   regression lens's P3 over the frontier's P2: `PR465-FIFO-WRITER-JOIN-ESCAPES-DEADLINE`
   (ruling r174) and `PR460-FIRST-MAIN-ONLY` (ruling r167).
2. Each record kept a `P2_` file name and `severity: P2`, and its text states both grades (commits
   `be5b2980` and `cb2495ce`).
3. The findings directory, whose names sort worst first, listed two P3 defects among the open P2s.

Raised by #469's first and only review pair at `683cc965`: the frontier as this id, the regression
lens as its item 2, `PR469-FIFO-JOIN-GRADE`, the same defect and this finding's alias (saved texts
`~/selfhost-findings-20261201/evidence/review-frontier-683cc96.md:25` and
`~/selfhost-findings-20261201/evidence/review-regression-683cc96.md:7`). #469's ledger, merged with
it as `4c58f99f`, carries it `deferred`. The note records why: the regrade renames each file, an
engine worker cannot rename or delete one, both of #469's grade tasks parked on that, and the
answers had each record keep its path and `severity: P2` and state both grades
(`~/selfhost-findings-20261201/evidence/answer-c-first-main-grade.txt`).

## On master

Half is closed. `PR465-FIFO-WRITER-JOIN-ESCAPES-DEADLINE`'s record,
`findings/P2_liveness_202612012031_the-fifo-test-joins-its-writer-with-no-bound-after-its-deadline.md`,
was deleted as resolved by `e1d3ef94` on 2026-12-02. The other half stands at `d62550f1`:
`findings/P2_correctness_202612012036_the-error-print-guard-reads-only-the-first-definition-of-main.md`
holds `id: PR460-FIRST-MAIN-ONLY` (line 2) and `severity: P2` (line 3), and its lines 31 to 33
record that the frontier graded it P2, which #460's ledger row keeps, and that ruling r167 adopted
the regression lens's P3 (`~/selfhost-rulings-20261113/r167-pr460-merge-decision/decision.md:24`).
This findings pull request does not make the rename: its tasks also run through engine workers.

## What the change that takes this up should do

Rename the `PR460-FIRST-MAIN-ONLY` record to its `P3_` name with `severity: P3`, keeping the
sentence that names the frontier's P2 as the review's history, and delete this record in the same
change. It is a change that can rename a file, which an engine worker cannot.
