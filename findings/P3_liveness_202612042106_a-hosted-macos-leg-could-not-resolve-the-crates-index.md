---
id: CI-MACOS-HOSTED-LEG-COULD-NOT-RESOLVE-THE-CRATES-INDEX
severity: P3
disposition: deferred
category: liveness
pr: 470
reviewed_sha: 9d3d6049c14c2c2e9dbb9f559414fcd0c8eb2334
location: .github/workflows/ci.yml:351
provenance: undetermined
first_bad:
guard: a recurrence, or the change that makes a test leg that failed before it compiled say so in its result
---

# A hosted macOS test leg could not resolve the crates index and ran no test

## Failure sequence

1. #470, at its head `9d3d6049`, enters the merge queue at 2026-12-02T09:59:59Z. The entry commit
   `c03abd5f` has the parents `e99713c6` and `9d3d6049` and the tree `e0a5c5f6`.
2. Run `46856709704` (`CI`, `merge_group`) starts job `143375055508`,
   `test (macos-latest, 1 of 12)`. Its step 6 runs
   `cargo test --all-targets --all-features -- ${{ matrix.tests }}` (`.github/workflows/ci.yml:351`)
   with that leg's test filters (log line 378).
3. Line 389 (10:00:42.488Z): `Updating crates.io index`. Lines 390-410, from 10:00:47.511Z to
   10:01:59.878Z: 21 warnings, the first
   `warning: spurious network error (3 tries remaining): [6] Couldn't resolve host name (Could not resolve host: index.crates.io)`
   and the last the same with `(1 try remaining)`.
4. Line 411 (10:02:06.455Z): "error: failed to get `anyhow` as a dependency of package
   `upstroke v0.1.0 (/Users/runner/work/upstroke/upstroke)`". Lines 413-423 give its causes,
   `unable to update registry` `crates-io`, `download of config.json failed` and
   `[6] Couldn't resolve host name (Could not resolve host: index.crates.io)` (line 423). Line 424:
   `##[error]Process completed with exit code 101.`
5. Step 6 ends `failure`; steps 7 and 8, `Capture the native host acceptance record` and
   `Capture the container capability observation`, are `skipped`. The run concludes `failure`.

## What the step runs

`.github/workflows/ci.yml` is the same at `c03abd5f` and at `master` `d62550f1`, and #470 changes
no path under `.github`. The job is `test (${{ matrix.leg }})` (line 279), on `macos-latest`
(line 280), with `timeout-minutes: 30` (line 281); this leg is `macos-latest, 1 of 12` (line 286);
its test step runs `cargo test --all-targets --all-features -- ${{ matrix.tests }}` (line 351).

## The sighting

Ruling r191 ordered this record as a new P3, with its frontmatter
(`~/selfhost-rulings-20261113/r191-pr470-queue-network-red/decision.md:54`).

| run | job | platform | date | pull request | checkout |
|---|---|---|---|---|---|
| `46856709704` (`merge_group`), attempt 1 | `143375055508`, `test (macos-latest, 1 of 12)`, runner `GitHub Actions 1000016732` | a GitHub-hosted `macos-latest` runner, image `macos-26-arm64` version `20261123.0526.1` (log lines 17-18) | 2026-12-02, 10:00:21Z to 10:02:10Z | #470 at `9d3d6049` | `c03abd5f` (log line 111), the queue's entry commit |

The job log as GitHub's API serves it, with ANSI escape sequences removed:
`~/selfhost-findings6-20261204/evidence/logs-c/job-143375055508.plain.log`, SHA-256
`45ea12e6f1b34a922444841cbbb9b48a287d317aa91d4805855a249bcdcbe0aa`. Fetched on 2026-12-04 at
20:44Z, it is byte-identical, raw, to the copy saved on 2026-12-02,
`~/selfhost-plan-prompt-20261201/pr2/evidence/queue-46856709704/job-143375055508.raw.log`.

- Line 366: `Restored from cache key "v0-rust-test-macos-Darwin-arm64-6fdfbada-4dc3083c" full match: true.`
  Line 389, the step's first line after its header, is `Updating crates.io index`.
- Line 424 is the log's only `##[error]` line. The log has no `Compiling`, `Running`, `test result:`
  or `FAILED` line.
- The job record (`~/selfhost-findings6-20261204/evidence/logs-c/job-143375055508.json`):
  steps 1 to 5 `success`; step 6 ran 10:00:42Z to 10:02:06Z and ended `failure`; steps 7 and 8
  `skipped`.
- The run's attempt-1 job list
  (`~/selfhost-findings6-20261204/evidence/logs-c/run-46856709704-attempt-1-jobs.json`): 44 of its
  46 jobs `success`, from 10:00:21Z to 10:10:38Z; the other failure was the aggregate `upstroke-ci`
  (job `143381096366`).
- Leg 5 of 12 of the same run, job `143375054890`, 10:00:22Z to 10:08:17Z, `success`, checked out
  `c03abd5f` (log line 111) on the same image version (line 18). Its line 366 restores the same
  cache key; its line 389 (10:00:43.649Z) is the same `Updating crates.io index`, and line 390
  (10:00:44.721Z) is `Compiling upstroke v0.1.0 (/Users/runner/work/upstroke/upstroke)`. It holds no
  `warning: spurious network error` line. Its log:
  `~/selfhost-findings6-20261204/evidence/logs-c/job-143375054890.plain.log`, SHA-256
  `aef0da9f85af47b451dd7929b5496d57707d5fadb280ddb3a2c0fb17f2038c8a`, raw byte-identical to
  `~/selfhost-plan-prompt-20261201/pr2/evidence/r191-leg5-143375054890/job-143375054890.raw.log`.
- #470 was converted to a draft at 10:04:11Z and left the queue at 10:11:04Z (its timeline events,
  `~/selfhost-plan-prompt-20261201/pr2/evidence/r191-record/timeline-queue-events.jsonl`).

## The same tree passed

The note records that ruling r191 had the unchanged head enqueued once more. The entry commit
`1cd1f3df` has the same parents and tree as `c03abd5f`: `e99713c6`, `9d3d6049`, `e0a5c5f6`.

- CI run `46862762837` (`merge_group`), attempt 1, concluded `success`, 46 of its 46 jobs `success`,
  from 10:35:48Z to 10:47:09Z
  (`~/selfhost-findings6-20261204/evidence/logs-c/run-46862762837-attempt-1-jobs.json`).
- Its leg 1 of 12, job `143396070899`, 10:35:51Z to 10:45:34Z, ran on image version
  `20261130.0538.1` (log line 18), a later version than the red's, and checked out `1cd1f3df`
  (line 111). Line 363 restores the same cache key; line 386 is `Updating crates.io index` and line
  387 `Compiling upstroke v0.1.0 (/Users/runner/work/upstroke/upstroke)`; its ten `test result:`
  lines all read `ok`, the first at line 405; it holds no `warning: spurious network error` line and
  no `##[error]` line. Its log:
  `~/selfhost-findings6-20261204/evidence/logs-c/job-143396070899.plain.log`, SHA-256
  `e6c292477822daffc40b28a46760ae936d6513abbe903fee98648302aa96554b`.
- #470 merged at 10:47:37Z; its merge commit is the entry commit, `1cd1f3df`, which is on `master`
  (`~/selfhost-plan-prompt-20261201/pr2/evidence/r191-record/pr-470-merged.json`).

## What is and is not established

- **Established:** the leg's `cargo` logged `Updating crates.io index` at 10:00:42.488Z and its
  first warning that it could not resolve `index.crates.io` at 10:00:47.511Z, and the leg failed at
  10:02:06Z with that cause, before it compiled anything or ran any test; another leg of the same
  run, on the same checkout and image version, restored the same cache, logged
  `Updating crates.io index` at 10:00:43.649Z and `Compiling` at 10:00:44.721Z, and passed; the same
  tree's next entry passed every job.
- **Not established:** why the runner could not resolve the host, and whether the fault was confined
  to one runner.
- The log does not show the runner's resolver configuration, or any name lookup other than cargo's.
- *Inferred, not established:* a fault in the name resolution or network of the one hosted runner
  the leg ran on.
- *Inferred, not established:* a fault outside the runner, in resolving `index.crates.io`, that this
  leg's fetch met and that left no warning in leg 5's log.
- These readings are not exhaustive.
- **Not established: the rate.**

## What the change that takes this up should do

Keep the leg failing when cargo cannot fetch its dependencies, with no retry, skip or weaker check
added. Make observable, in the job's result, that the leg failed before it compiled anything or ran
any test.
