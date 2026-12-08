---
id: CI-POLICY-RUN-STARTUP-FAILURE-WITH-NO-JOB
severity: P3
disposition: deferred
category: liveness
pr: 487
reviewed_sha: c1d2109a1c4fbf1fa355a679e0eeaacbc6a9b42c
location: .github/workflows/pr-policy.yml:13
provenance: undetermined
first_bad:
guard: a recurrence outside a declared GitHub Actions incident, or a change that lets a check that never started be requested again
---

# A policy run ended in startup failure with no job and no log

## Failure sequence

1. #487 is a draft at its head `c1d2109a` (tree `61dd8683`). Policy run 47897387332 and CI run
   47897387305, both created at 19:01:00Z on 2026-12-07, passed that head
   (`~/selfhost-fix-t2t4-20261207/evidence/r230-scratch/step5/policy-47899868309/runs-by-sha.txt`).
   The merge worker makes the ready step, `gh pr ready 487`, which returns at 19:13:07Z
   (`~/selfhost-fix-t2t4-20261207/evidence/r230-enqueue.txt:45`).
2. At `c1d2109a`, `.github/workflows/pr-policy.yml:11-13` start the workflow on `pull_request`
   events into `master` of the types `opened`, `edited`, `synchronize`, `reopened` and
   `ready_for_review`. Run 47899868309 (`Pull request policy`, event `pull_request`, attempt 1, head
   `c1d2109a`, pull request #487) is created at 19:16:47Z, 220 seconds after the ready step. Its
   record reads `completed` and `startup_failure`, created, started and updated in that same second
   (`run.json`).
3. Its check suite, 129499446952, reads `startup_failure`, `latest_check_runs_count` 0,
   `rerequestable` false and `runs_rerequestable` false (`check-suite.json`). At 19:17Z GitHub
   answers a request for the run's logs with HTTP 404 (`no-log.txt`). The run has no job, and no
   validator runs.
4. The worker stops: it returns #487 to draft with `gh pr ready 487 --undo` at 19:18:04Z
   (`~/selfhost-fix-t2t4-20261207/evidence/r230-enqueue.txt:49-50`) and posts one stop comment,
   7493400666 (`~/selfhost-fix-t2t4-20261207/evidence/progress.md:202`). GitHub reads #487 as
   `MERGEABLE` and `BLOCKED` at 21:15Z, before a second ready step
   (`~/selfhost-fix-t2t4-20261207/evidence/r233-enqueue.txt:18`), and as `MERGEABLE` and `CLEAN` at
   21:18Z, after the policy run that step started succeeded (`:34` there).

## What the workflow runs

No test ran, so no assertion failed. At `c1d2109a` the workflow's one job, `policy`, is named
`upstroke-pr-policy`, runs on `ubuntu-latest` and has a limit of five minutes
(`.github/workflows/pr-policy.yml:37-40`). Its steps check out the tree, resolve the pull request
under review (`:54`), and run the two validators (`:90`, `:136`). `.github/workflows/pr-policy.yml`
is the same at master `b87a43ac` as at `c1d2109a` (`git diff` between them prints nothing), so those
are master's lines too. #487 changed no path under `.github/`: `git diff` from its base `486a43f5`
to `c1d2109a` prints nothing there.

## The sighting

| run | job | platform | date | pull request | checkout |
|---|---|---|---|---|---|
| `47899868309` (`pull_request`), attempt 1 | none: the run lists no job, and its check suite no check run | none assigned; the job asks for `ubuntu-latest` (`.github/workflows/pr-policy.yml:39`) | 2026-12-07: created, started and updated 19:16:47Z | #487 at `c1d2109a` | none: no job ran, so nothing was checked out |

There is no job log. The run's and the suite's API records stand in for one, saved at 19:17Z in
`~/selfhost-fix-t2t4-20261207/evidence/r230-scratch/step5/policy-47899868309/`, whose `SHA256SUMS`
has SHA-256 `3bf1ff83ab78eff28065d4930436f537efc793c533c97fb0c9c4e7f31080958e`:

- `run.json`, SHA-256 `13232c4339a77cb964afa6c2ba3381919edbbd925585adccc0abc80358e2c864`: `status`
  `completed`, `conclusion` `startup_failure`, `created_at`, `run_started_at` and `updated_at`
  2026-12-07T19:16:47Z, `run_attempt` 1, `head_sha` `c1d2109a`, `check_suite_id` 129499446952, and
  one `pull_requests` entry, #487 on base `486a43f5`.
- `check-suite.json`, SHA-256 `ef801bac8f3d462f83b8abcacca140901c2ba5a32915fafbe652d4c999e101f5`:
  app `github-actions`, `conclusion` `startup_failure`, `latest_check_runs_count` 0, `rerequestable`
  and `runs_rerequestable` false.
- `no-log.txt`: the logs request answered HTTP 404, the run has 0 jobs, and the suite 0 check runs.
  `runs-by-sha.txt`: the seven runs on `c1d2109a` at that time, 47899868309 the newest.

## GitHub's incident, and #488's policy run

- githubstatus.com incident `53t083fsgv4t`, "Disruption with GitHub Actions", impact `critical`,
  components Actions and Pages, was created at 19:29:21Z, 12 minutes 34 seconds after run
  47899868309, and resolved at 20:09:21Z
  (`~/selfhost-fix-t2t4-20261207/evidence/r233-scratch/hosted/read1/b-incidents.json`, SHA-256
  `996331ba71a7661ac05b76d15b1a45d0004d3083a74b1b0032715e22ebf4efc3`, read at 21:15Z). Its update of
  19:32:19Z says "Users may experience failures or delays when queueing and running workflows." No
  update names a run or a repository.
- At 19:32Z the unresolved list held it as `investigating`, and component `br0l2tvcx85d` (Actions)
  read `major_outage` (`~/selfhost-fix-t2t4-20261207/evidence/r232-outage-20261207T193212Z/`, whose
  `SHA256SUMS` has SHA-256 `828b21d194be341e4e29deb8855276b136a1ca8f16834d30a6a7a847e0a36a58`).
- #488's policy run 47900386819 (`Pull request policy`, `pull_request`, attempt 1, head `e194874a`)
  was created, started and updated at 19:24:19Z and ended `startup_failure`. Its jobs listing is
  empty, and its check suite 129502268570 has no check run and reads `rerequestable` false
  (`~/selfhost-fix-notifier-20261207/evidence/r234-hosted/`, read at 21:47Z; `run-47900386819.json`
  there has SHA-256 `8bc664547ae8d6716a2ddd75115399fd8b771c80d8cfbb726dfa2863b24fbac9`). No read of
  its log is saved there.
- The repository's run listing filtered on `startup_failure` held these two runs and no other at
  20:47Z and at 21:15Z (`e-startup-failures.json`, `total_count` 2, in
  `~/selfhost-fix-t2t4-20261207/evidence/r232-scratch/hosted/read1/` and
  `~/selfhost-fix-t2t4-20261207/evidence/r233-scratch/hosted/read1/`).

## The same head passed

Run 47899868309 checked out nothing, so no run can be shown to share its tree in
`findings/PROCESS.md` §10's sense; these are runs on the same head `c1d2109a`, each checking out
GitHub's merge of it into the `master` of its moment, which is not recorded here. The three policy
runs before it on that head, 47890282432, 47890490027 and 47897387332, each ended `success`
(`runs-by-sha.txt`). Under ruling r232 and its continuation 1, the ready step was made once more at
21:17:03Z (`~/selfhost-fix-t2t4-20261207/evidence/r233-enqueue.txt:30`). Policy run 47921126574
(`pull_request`, attempt 1) was created at 21:17:08Z, five seconds later, and ended `success` at
21:17:21Z (`~/selfhost-fix-t2t4-20261207/evidence/r233-scratch/step5/policy-47921126574.json`), its
`upstroke-pr-policy` check run 146984098861 (`r233-enqueue.txt:32-33`). #487 merged at 21:31:19Z as
`49115624` (`:62` there).
