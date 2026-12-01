---
id: CI-WINDOWS-HOSTED-SHARD-ENDED-AT-ITS-LIMIT-WITH-A-SILENT-SUITE-STEP
severity: P3
disposition: deferred
category: liveness
pr: 463
reviewed_sha: 9e761beaf35f58c7de5ed099e58a21993c1f7a36
location: .github/workflows/ci.yml:772
provenance: undetermined
first_bad:
guard: a recurrence on any hosted Windows leg, or the change that prints what the build and each harness had written when a limit ends the leg
---

# A hosted Windows shard ended at its 40-minute limit with its suite step silent

Recorded under ruling r168, step 3
(`~/selfhost-rulings-20261113/r168-pr463-windows-shard-at-limit/decision.md:16`), in the shape
`findings/PROCESS.md` §10 gives.

Line citations into `.github/workflows/ci.yml` are to the file at `9e761bea`. It is byte-identical
at `5fdf1808`, so `464de23`, GitHub's merge of `9e761bea` into `5fdf1808`, holds the same file
(copy: `~/selfhost-amend-docs-20261201/logs/r168/ci-9e761bea.yml`). It is unchanged at `0b414313`
and on master `ee38957d`.

## Failure sequence

1. Run `46598810113` (`pull_request`), attempt 1, is the CI run that #463's body edit started. It
   starts `test (windows-latest, 15 of 22)`, job `142474557541`, at 07:29:55Z.
2. The job fetches `464de23eb3ce6ba9d39b43fa73fe412119cc63ef` (log line 82) and checks it out
   (line 191).
3. The step `Test, and witness that the suite ran` (`ci.yml:772`) begins at 07:32:24.80Z
   (line 398). Its script, shell and environment end at line 420, `##[endgroup]`, at 07:32:24.97Z.
4. The log has no line after 07:32:24.97Z until 08:09:56.70Z. There, line 421 reads
   `##[error]The operation was canceled.`
5. GitHub ends the job at 08:10:20Z, 40 min 25 s after its start. The job's limit is
   `timeout-minutes: 40` (`ci.yml:581`). The two capture steps are `skipped`.
6. The aggregate `upstroke-ci` (job `142493797201`) fails on
   `TEST_WINDOWS_HOSTED_RESULT: cancelled`.

The log names no test, no assertion and no failure message.

## What the step asserts

No test is named, so no test's assertion can be cited. The step, at the commit that ran, does the
following:

- It builds every harness with
  `cargo test --all-targets --all-features --no-run --message-format=json-render-diagnostics` under
  `Start-Process`, with the build's two streams sent to files in `RUNNER_TEMP` (`:778-779`). It
  prints the build's errors only when the build fails (`:780`).
- It runs each harness in turn under `Start-Process` with shard 15's filters (`:782`). That is 81
  filters at `:629`, with the floor 13 at `:630`. Each harness's two streams go to files.
- After the loop, it prints each harness's stderr and stdout. It then lists every process named
  `upstroke*` that is still running and asks Windows to stop it (`:783`).
- It fails on a harness's non-zero code (`:785`), on a process left running (`:786`), or on fewer
  passing tests than the floor (`:787-788`).
- It prints `shard 15 of 22 reported N passing tests; its floor is 13` (`:789`).

The workflow's own comment says so too. The script "prints the files and counts from them after the
loop" (`:728-731`). And if "a harness itself does not end, the listing is never reached, and the
job's limit still ends the leg" (`:769-771`).

## The sighting

| run | job | platform | date | pull request | checkout |
|---|---|---|---|---|---|
| `46598810113` (`pull_request`), attempt 1 | `142474557541`, `test (windows-latest, 15 of 22)`, runner `GitHub Actions 1000014071` | GitHub-hosted `windows-latest`: image `windows-2025-vs2026` version `20261123.321.1`, Microsoft Windows Server 2025, runner version 2.338.2 | 2026-12-01: created 07:29:49Z, started 07:29:55Z, completed 08:10:20Z | #463 at `9e761bea` | `464de23`, GitHub's merge of `9e761bea` into `5fdf1808` |

**The job log.** GitHub's API served it at `actions/jobs/142474557541/logs`, fetched with
`gh api --allow-escape-sequences`. Two copies are saved:

- `~/selfhost-amend-docs-20261201/evidence/ci-red-1/job-142474557541.log`, with ANSI escape
  sequences removed, SHA-256 `e8a134308b158d7b7c7d62bbf7a1e0ae05eb398efda3edfbcee446b5816ef487`,
  438 lines.
- The response as served, beside it as `job-142474557541.raw.log`, SHA-256
  `45dbf796b894428fe6e4e7bd777322e2ee9e9b0967be05df841a125d83df9f8a`.

Both are listed in that directory's `SHA256SUMS`.

**Facts by line:**

- Line 1: `Current runner version: '2.338.2'`.
- Lines 12, 17 and 18: Microsoft Windows Server 2025; image `windows-2025-vs2026`; version
  `20261123.321.1`.
- Line 82: `fetch … origin +464de23eb3ce6ba9d39b43fa73fe412119cc63ef:…`.
- Line 191: `HEAD is now at 464de23 Merge 9e761beaf35f58c7de5ed099e58a21993c1f7a36 into 5fdf1808493e1d7113c5b102cf322c15de3d04ae`.
- Lines 279-281: `info: downloading 4 components` at 07:30:56.99Z, then
  `1.97.1-x86_64-pc-windows-msvc installed` at 07:32:07.93Z, 71 s later. The two passing logs of
  this checkout (below) have the same two lines at their lines 197 and 199, 7.7 s and 7.8 s apart.
- Line 398: the step's group opens at 07:32:24.80Z. Lines 399-412 are its script. Lines 413-419 are
  its shell and environment, with `UPSTROKE_TEST_TEMP_FOLDS_CASE: 1` at line 419.
- Line 420: `##[endgroup]` at 07:32:24.97Z. This is the step's last line.
- Line 421: `##[error]The operation was canceled.` at 08:09:56.70Z.
- Lines 422-436: the checkout action's post-job clean-up, 08:09:58Z to 08:10:12Z.
- Line 437: `Cleaning up orphan processes` at 08:10:18.10Z. No line after it names a process.
- Line 438, the last line: the warning that actions targeting Node.js 20 are forced to run on
  Node.js 24.

**The API's other records.**

- The job's check-run annotations name two failures: "The job has exceeded the maximum execution
  time of 40m0s" and "The operation was canceled." They also carry the Node.js 20 warning. The file
  is `~/selfhost-amend-docs-20261201/evidence/ci-red-1/annotations.txt`, SHA-256
  `ab501b7ecd7dfdc15ab98a33f3a358dd428107267b143a3a21665a8be0de25e2`.
- The job record is in the run's attempt-1 job list,
  `~/selfhost-amend-docs-20261201/evidence/r168/pre-rerun/jobs-attempt-1.json`, listed in that
  directory's `SHA256SUMS`. It gives these steps: steps 1 to 4 `success`; step 3,
  `Install the image's toolchain`, from 07:30:49Z to 07:32:18Z; step 5, the suite step,
  `cancelled`, 07:32:24Z to 08:09:56Z; steps 6 and 7, the captures, `skipped`; steps 14 and 15
  `success`.
- In the same list, the run's other 21 hosted Windows legs passed in 305 s to 543 s from start to
  end. Of the run's 46 attempt-1 jobs, the two that did not pass are this leg and the aggregate.
- The aggregate's log, as served, is `…/evidence/r168/pre-rerun/142493797201.api.log`, SHA-256
  `3c15374ef43011d031ec703a9f6e58b267466076fea814ffc6adb5eae62a787b`. Line 52 reads
  `TEST_WINDOWS_HOSTED_RESULT: cancelled`. Lines 46-51 give the other six gates, each `success`.
