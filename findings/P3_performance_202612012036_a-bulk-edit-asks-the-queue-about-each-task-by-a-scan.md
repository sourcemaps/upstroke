---
id: PR454-BULK-EDIT-QUEUE-SCAN
severity: P3
disposition: deferred
category: performance
pr: 454
reviewed_sha: b559933b0d76eb8ead28cfa9f41c621549aa4fc9
location: src/topology/fold/check_amendment.rs:147
provenance: introduced_by_feature
first_bad: 67bf8075f9ed66598cc3c7389e4f2b3b0d444780
guard: a fix of its own, which lets the queue answer for a task without a scan, before the first release that writes schema-4 logs
---

# A bulk edit asks the queue about each task by a scan

## Failure sequence

1. N candidates are queued.
2. One record that edits N other pending tasks is offered.
3. The check asks the queue about each task by a scan of every entry.
4. Admission costs N times N comparisons: 13.6 ms at 2,048 of each and 52.3 ms at 4,096, in a debug
   build.

Measured by #454's second review pair at `b559933b`,
`https://github.com/sourcemaps/upstroke/pull/454#issuecomment-7287943931` and
`https://github.com/sourcemaps/upstroke/pull/454#issuecomment-7287944514` and
`https://github.com/sourcemaps/upstroke/pull/454#issuecomment-7287945046` (frontier, its JSON
verdict, regression lens); the triage `~/selfhost-amend-fold-20261129/evidence/round2-triage.md` and
the operator's witnesses `~/selfhost-amend-fold-20261129/evidence/round2-witnesses/`. Graded by
ruling r148; #454's ledger, merged with it as `23cfb8d6`, carries it `deferred`. The call is #454's;
the scan is master's, and master's per-task refresh calls it the same way.

## On master

At `ee38957d`, the check sets `queued: self.queue.holds_task(*key)` for each task
(`src/topology/fold/check_amendment.rs:147`), and `holds_task` scans every entry
(`src/topology/queue.rs:79-81`).

## What the change that takes this up should do

Let the queue answer for a task without a scan, before the first release that writes schema-4 logs.
No test pins the cost.
