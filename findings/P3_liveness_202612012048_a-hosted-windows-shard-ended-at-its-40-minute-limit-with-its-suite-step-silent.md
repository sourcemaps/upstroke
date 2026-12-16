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

The log names no test that ran or failed and no test's assertion. The only test names in it are
shard 15's filters, echoed with the step's script (line 405), and its only error line is the
cancellation at line 421.

## What the step asserts

No test that ran is named, so no test's assertion can be cited. The step, at the commit that ran,
does the
following:

- It first checks that Cargo's compiler, the `rustc` on `PATH` and `cargo` are all 1.97.1, and
  throws otherwise (`:776-777`).
- It builds every harness with
  `cargo test --all-targets --all-features --no-run --message-format=json-render-diagnostics` under
  `Start-Process`, with the build's two streams sent to files in `RUNNER_TEMP` (`:778-779`). If
  the build fails, it prints the build's stderr file and exits (`:780`); otherwise that file is
  printed only after the loop (`:783`).
- It runs each harness in turn under `Start-Process` with shard 15's filters (`:782`). That is 81
  filters at `:629`, with the floor 13 at `:630`. Each harness's two streams go to files of its
  own, which are then appended to the suite's stdout file and to the build's stderr file (`:782`).
- After the loop, it prints the stderr file, which holds the build's stderr and each harness's, and
  then each harness's stdout. It then lists every process named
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

## The same tree's passes

The same checkout, `464de23`, passed this leg twice. It is the same commit, so it is the same tree.
Each pass's log was served by the API and saved with ANSI escape sequences removed.

**Run `46591889137` (`pull_request`), attempt 1, job `142451492464`.** This is the pull request's
first CI run.

- Runner `GitHub Actions 1000013964`, from 06:37:32Z to 06:44:51Z. All 9 steps `success`. The suite
  step ran from 06:37:50Z to 06:44:25Z.
- Log: `…/evidence/r168/pre-rerun/push-run-shard15-142451492464.plain.log`, SHA-256
  `4d7a0028b1c354d9326fb0f93c544cf58999ebb02faa194413b7529c5d0aa0f7`.
- Line 109: checkout `464de23`.
- Line 364: `running 31 tests`.
- Line 401: `test result: ok. 28 passed; 0 failed; 3 ignored; 0 measured; 3929 filtered out; finished in 235.04s`.
- Line 403: `shard 15 of 22 reported 28 passing tests; its floor is 13`.
- Lines 861 and 938: the two captures, each `ok`.
- The longest report time is 142.209 s, for
  `workspace_manager::tests::sampled_git_child_kills_every_residue_classified_and_recovered`
  (line 399).
- `engine::topology::coordinator::tests::interleaving::reduced_limits_and_adverse_completion_orders_reach_run_finished_within_the_step_bound`
  printed "has been running for over 60 seconds" (line 380) and then `ok <123.271s>` (line 397).

**Run `46598810113`, attempt 2, job `142501462521`.** This is the one re-run of this job by its id,
under ruling r168, issued at 08:25:20Z.

- Runner `GitHub Actions 1000014281`, from 08:25:25Z to 08:32:37Z. All 9 steps `success`. The suite
  step ran from 08:25:46Z to 08:32:10Z.
- Log: `…/evidence/r168/142501462521.plain.log`, SHA-256
  `d536b2f2e7bd10e07e3482f1d538197b974fd8646717e2285da5789515d6fdd6`.
- Line 109: checkout `464de23`.
- Line 364: `running 31 tests`.
- Line 399: `test result: ok. 28 passed; 0 failed; 3 ignored; 0 measured; 3929 filtered out; finished in 229.96s`.
- Line 401: the same step line as the first pass.
- Lines 859 and 936: the two captures, each `ok`.
- The longest report time is 141.546 s, for the same test (line 397).
- The bounded interleaving test printed "has been running for over 60 seconds" (line 382) and then
  `ok <118.457s>` (line 395).
- Its 31 test names and outcomes equal the first pass's.
- The aggregate, job `142505275053`, reads `TEST_WINDOWS_HOSTED_RESULT: success` (line 52 of
  `…/evidence/r168/142505275053.plain.log`, SHA-256
  `765e61edd34e16620b1eaa5ad3afa268853b6c88b77d0285a81f1fbb0e45eb91`). The run concluded `success`.
- The proof's record is `…/evidence/r168/r168-attempt-2.json`, SHA-256
  `e9808f4cf28ff4752ef4405b25f64b026e8f6501e29020ba29a655a12fc58ef6`. That directory's
  `R168-SHA256SUMS` lists it and the logs above.

## What is and is not established

- **Established:** the suite step began at 07:32:24Z and wrote no line to the log until GitHub
  cancelled it at 08:09:56Z.
- **Established:** GitHub ended the job 40 min 25 s after its start, under the time-limit
  annotation. The capture steps were skipped, and the aggregate failed as the leg's dependent.
- **Established:** the same commit passed this leg at 06:44Z and at 08:32Z. Each pass ran the same
  31 tests, 28 passed and 3 ignored, with 6 min 35 s and 6 min 24 s of suite-step time.
- **Established:** on this runner, 71 s passed between log line 279, which announces the
  toolchain's download, and line 281, which reports it installed; the log does not split the
  download from the install. In each pass the same two lines are under 8 s apart.
- **Not established:** whether the build ended.
- **Not established:** whether any harness started, or whether any test ran.
- **Not established:** which process, if any, was running when the limit came.
- **Not established:** that any process was left at the clean-up. Line 437 names none.

## What the log does not show

- The build's output. The step sends both its streams to files. It prints the stderr file at once
  only for a failed build (`ci.yml:780`), and otherwise only after the harness loop (`ci.yml:783`);
  it never prints the build's JSON output.
- Any harness's output. The step prints it only after the loop (`ci.yml:783`).
- The processes alive at 08:09:56Z.
- What the runner did between 07:32:24.97Z and 08:09:56.70Z.

## Candidate readings

- *Inferred, not established:* the build of the harnesses had not ended when the limit came.
- *Inferred, not established:* one of shard 15's harnesses did not end.
- *Inferred, not established:* the build and the harnesses were still advancing, slowly: the step
  had run more than five times as long as either pass's suite step (6 min 35 s and 6 min 24 s).
- *Inferred, not established:* the runner stopped running the step's processes.

These readings are not exhaustive.

## The rate

Not established: the rate.

## Other findings

Ruling r168 reads this red as no sighting of either finding below (`decision.md:9`, citing
`findings/PROCESS.md:906`): the log names no test that ran or failed and no assertion. Line
citations are to
master `0b414313`; the three files are unchanged on `ee38957d`.

- `CI-FLAKE-WINDOWS-INTERLEAVING-TIME-BOUNDS`
  (`findings/P3_liveness_202611211601_two-interleaving-tests-ran-past-their-time-bounds-on-hosted-windows.md:14`,
  `:39-44`) records
  `reduced_limits_and_adverse_completion_orders_reach_run_finished_within_the_step_bound`, a test
  this shard runs, as one of two tests that ran past their 120 s bounds on one hosted Windows leg.
- `CI-WINDOWS-HOSTED-JOB-OUTLIVED-ITS-TESTS`
  (`findings/P3_liveness_202611162300_a-windows-test-job-never-ended-after-its-tests-passed.md:60-61`)
  records a hosted Windows job whose harnesses had all reported a pass. Its step then produced no
  output for about 88 minutes, and the job's limit cancelled it.

The [the final sweep closure PR](https://github.com/sourcemaps/upstroke/pulls?q=is%3Apr+head%3Afindings%2Fclose-p2-sweep-batch-two) closed `PR322-RG2-QUEUE-WINDOWS-LANE-AT-ITS-TIMEOUT` after the single hosted job was split into shards. The [original timing record](https://github.com/sourcemaps/upstroke/blob/ee38957d7bcf6b569deeeebdd54cb92608a423fb/findings/P3_liveness_202609260218_the-queue-windows-lane-runs-at-its-timeout.md#L16-L18) reports that the 45-minute job had run the full suite in 28m14s and 35m29s, and was cancelled after 45m06s.

## What the change that takes this up should do

Keep the leg's pinned shard time limit (25 minutes after PR #543's build-once archive move; 40
minutes at the time of this sighting) and every test the leg runs, with no retry, skip or weaker
assertion.

Make observable, when a limit ends the leg, what the build and each harness had written by then.
