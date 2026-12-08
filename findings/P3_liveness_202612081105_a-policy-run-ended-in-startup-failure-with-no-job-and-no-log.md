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
under review (`:54`), and run three validator scripts in two steps: `validate-pr-body.sh` and
`validate-pr-ledger-evidence.sh` in the step at `:90` (`:95-96`), and `validate-pr-branch.sh` in the
step at `:136` (`:172`). `.github/workflows/pr-policy.yml`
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
(`runs-by-sha.txt`). A second session under ruling r232 and its continuation 1 stopped before its
ready step, on `blocked-by-rules` in the draft audit row
(`~/selfhost-fix-t2t4-20261207/evidence/r232-enqueue.txt:21-24`). Ruling r233 allowed that token in
the draft row (`~/selfhost-rulings-20261113/r233-pr487-audit-row-blocked/decision.md:9`), and under
it, with r232 and its continuation 1, a third session made the ready step once more at 21:17:03Z
(`~/selfhost-fix-t2t4-20261207/evidence/r233-enqueue.txt:1`, `:30`). Policy run 47921126574
(`pull_request`, attempt 1) was created at 21:17:08Z, five seconds later, and ended `success` at
21:17:21Z (`~/selfhost-fix-t2t4-20261207/evidence/r233-scratch/step5/policy-47921126574.json`), its
`upstroke-pr-policy` check run 146984098861 (`r233-enqueue.txt:32-33`). #487 merged at 21:31:19Z as
`49115624` (`:62` there).

## What is and is not established

- **Established:** run 47899868309 ended `startup_failure` in the second it was created, 220 seconds
  after the ready step; it has no job and its check suite no check run; GitHub served no log for it;
  its check suite reads not re-requestable; no validator ran on that event. The next ready step's
  policy run on the same head succeeded.
- **Not established:** why the run did not start; why it was created 220 seconds after the ready
  step; that a second request at the time would have started it.
- Neither `run.json` nor `check-suite.json` has a field that gives a reason for the conclusion, and
  there is no job or log to hold one.
- The incident names no run and no repository, and was declared 12 minutes 34 seconds after run
  47899868309 was created.
- Earlier that day #485's ready step returned at 12:08:57Z and its policy run 47817072151 was
  created at 12:09:01Z, four seconds later
  (`~/selfhost-fix-pool-refusal-20261207/evidence/r227-enqueue.txt:10-11`).
- *Inferred, not established:* the run did not start because of the disruption GitHub declared at
  19:29:21Z as incident `53t083fsgv4t`; this rests on the incident's times and words alone, since
  the incident names no run and was declared after the run.
- *Inferred, not established:* a fault on GitHub's side other than that incident.
- *Inferred, not established:* something in the `ready_for_review` event or in the workflow file at
  `c1d2109a` that GitHub refused at startup.
- These readings are not exhaustive.
- Not established: the rate.

`GATE-PR-POLICY-QUEUE-ENTRY-FAILED-ON-A-GITHUB-504`
(`findings/P3_liveness_202611301640_a-queue-entrys-policy-job-failed-on-a-github-504-before-any-validator-ran.md:16-29`)
records a policy run on a merge-queue entry whose job started and failed in its step 3 on an HTTP
504 from GitHub, with a job log, before either validator step ran.

## The CI run on #488 that stayed queued

#488's CI run 47900194870 (`CI`, `pull_request`, attempt 1, head `e194874a`) was created at
19:21:39Z on 2026-12-07 and stayed `queued`, its jobs listing empty and its check suite 129501288715
without a check run (`~/selfhost-fix-notifier-20261207/evidence/r234-hosted/run-47900194870.json`,
SHA-256 `2e17651c99d67c0a3a09d85f4cbb224eb7acfdcc97c475a5cb808525ae5e4665`, read at 21:47Z). GitHub
was asked three times to end it, and the run's record read about three minutes
after each refusal was byte-equal to that read: `gh run cancel` at 21:48:07Z exited 1 with "Cannot
cancel a workflow run that is completed"; a `force-cancel` request at 21:51:22Z exited 1 with HTTP
409 and "Cannot cancel a workflow run that has not been queued yet."
(`~/selfhost-fix-notifier-20261207/evidence/r234-cancel/`); a `DELETE` of the run at 22:05:24Z
exited 1 with HTTP 403 and "Could not delete the workflow run", with the header
`X-Accepted-Github-Permissions: actions=write`, which does not show that the token lacked that
permission, and seven listings 30 seconds apart, to 22:08:29Z, still held the run `queued`
(`~/selfhost-fix-notifier-20261207/evidence/r234c1-delete/`). The cancel and the `force-cancel`
request were made under ruling r234 point 3, which orders a stop if the run is still not `completed`
after both (`~/selfhost-rulings-20261113/r234-pr488-ci-stuck-queued/decision.md:40`). The `DELETE`
was made under ruling r234's continuation 1, which replaced that point with one `DELETE`
(`decision-c1.md:9` there). A close and reopen of #488 at
22:09:31Z and 22:09:34Z then started CI run 47930981496 and policy run 47930981592 on the same head,
both created at 22:09:37Z and both `success`
(`~/selfhost-fix-notifier-20261207/evidence/r234-green/`). Ruling r234's continuation 2 gave the
kit's merge checklist, outside the repository, a value `RUNS_STRANDED` of words
`<run id>@<updatedAt>` (`~/selfhost-kit/merge-checklist.md:55`): its Runs block leaves such a run
out of its busy line only while the run reads `queued`, no conclusion, attempt 1, that `updatedAt`,
no job, and no check run on the head linking to it. #488 merged at 23:22:46Z as `1bdb50ed` with
`RUNS_STRANDED=47900194870@2026-12-07T19:21:39Z`
(`~/selfhost-fix-notifier-20261207/evidence/r231-values.env:17`,
`~/selfhost-fix-notifier-20261207/evidence/r231-enqueue.txt:26`). The run's last read, by id on
2026-12-08 at 11:00:53Z
(`~/selfhost-findings8-20261208/evidence/b-run-47900194870/run-47900194870.json`, SHA-256
`58aa9ca2b83ed21362ea487aef04415300bc5c94c11aa99f3bf0ca6815bdf9ce`), is `queued`, no conclusion,
attempt 1, `updated_at` 2026-12-07T19:21:39Z, with an empty `pull_requests` list where the whole
records read on 2026-12-07 named #488.

## Raised by

Ruling r232 point 9 files this record
(`~/selfhost-rulings-20261113/r232-pr487-ready-policy-startup-failure/decision.md:53`), and its
continuation 1 keeps it after the incident, with this guard, citing `MAINTAINING.md:109-113`
(`decision-c1.md:57-61` there; those lines are the same at `b87a43ac`). The note is
`~/selfhost-kit/evidence-unfiled/pr487-r232-ready-policy-run-startup-failure-47899868309.md`. Ruling
r234 point 10 and its continuation 2 point 6 add #488's CI run to it as the one paragraph above, not
as a second finding (`~/selfhost-rulings-20261113/r234-pr488-ci-stuck-queued/decision.md:64`,
`decision-c2.md:49` there; the note is
`~/selfhost-kit/evidence-unfiled/pr488-r234-ci-run-never-started-47900194870.md`).

## What the change that takes this up should do

Keep both contexts required on the pull request and on its queue entry, and keep a run with no job
from counting as a pass, with no retry, skip or weaker check in its place. Make observable why a run
ended `startup_failure` with no job, which event it was started for, and, on the pull request, that
a check it needs never started.
