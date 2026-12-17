---
id: CI-MACOS-HOSTED-LEG-ENDED-AT-ITS-LIMIT-IN-ITS-SUITE-STEP-WITH-NO-LOG
severity: P3
disposition: deferred
category: liveness
pr: 484
reviewed_sha: 76a12a92fa6364e08c6d6e952c4114a422b99b2c
location: .github/workflows/ci.yml:351
provenance: undetermined
first_bad:
guard: a recurrence on any hosted macOS leg, or the change that keeps what a leg's suite step had printed when GitHub serves no log for it
---

# A hosted macOS leg ended at its 30-minute limit inside its suite step, with no log

## Failure sequence

1. #484, at its head `76a12a92`, enters the merge queue. The entry commit `6af810b3`, committed at
   2026-12-07T05:27:45Z, has the parents `00a131a7` and `76a12a92` and the tree `736ef82d`, the
   head's tree (the API's commit record,
   `~/selfhost-fix-dotted-note-20261206/evidence/r225-scratch/note/entry-commit-6af810b3.json`).
2. Run `47756486508` (`CI`, `merge_group`), created at 05:28:03Z, starts job `146420925197`,
   `test (macos-latest, 2 of 12)`, on runner `GitHub Actions 1000020724` at 05:28:06Z.
3. Steps 1 to 5, from `Set up job` to `Configure git identity`, end `success` by 05:28:17Z. Step 6,
   the suite, `Run cargo test --all-targets --all-features --` with this leg's filters, starts at
   05:28:17Z. The job record gives it no end: it reads `in_progress`.
4. GitHub ends the job `cancelled` at 06:03:06Z, 35 min 0 s after its start, past the job's limit,
   `timeout-minutes: 30` (`.github/workflows/ci.yml:281` at `76a12a92`).
5. The aggregate `upstroke-ci` fails on `TEST_MACOS_RESULT: cancelled`, and the run concludes
   `cancelled`.

## What the step runs

`.github/workflows/ci.yml` is the same at the head `76a12a92`, at the entry `6af810b3` and at #484's
merge `455eb422`, the three commits having one tree, `736ef82d`; #484 changes no path under
`.github`. The job is `test (${{ matrix.leg }})` (line 279), on `macos-latest` (line 280), with
`timeout-minutes: 30` (line 281); this leg is `macos-latest, 2 of 12` (line 288), with the filters
of line 289; its suite step runs `cargo test --all-targets --all-features -- ${{ matrix.tests }}`
(line 351).

## The loss

Ruling r225 ordered this record as a new P3, with its frontmatter
(`~/selfhost-rulings-20261113/r225-pr484-hosted-limit/decision.md:54-57`).

| run | job | platform | date | pull request | checkout |
|---|---|---|---|---|---|
| `47756486508` (`merge_group`), attempt 1 | `146420925197`, `test (macos-latest, 2 of 12)`, runner `GitHub Actions 1000020724` | a GitHub-hosted `macos-latest` runner | 2026-12-07: created 05:28:04Z, started 05:28:06Z, completed 06:03:06Z | #484 at `76a12a92` | not read, as there is no log; the job record's `head_sha` is the entry commit `6af810b3`, and its step 2, `Run actions/checkout@11d5960a326750d5838078e36cf38b85af677262`, ended `success` |

GitHub serves no log for this job. Asked for it (`actions/jobs/146420925197/logs`), the API answered
HTTP 404 with a `BlobNotFound` body whose `Time` reads 06:04:20Z, 06:05:32Z and 06:05:57Z
(`~/selfhost-fix-dotted-note-20261206/evidence/queue-47756486508/job-146420925197.raw.log.failed`,
`.failed2` and `.failed3`), again at 06:21:39Z
(`~/selfhost-fix-dotted-note-20261206/evidence/r225-scratch/point2/joblog-146420925197.reply`,
SHA-256 `feaf04d5f5e7f12c29dc88b23c494dd8dff6c423e7c7f8ba378031b795dbf872`), and once more, read for
this record, at 2026-12-07T12:13:02Z
(`~/selfhost-findings7-20261207/evidence/g-reads/joblog-146420925197.reply`, SHA-256
`b90cc557a9c283707e5d1f872c6d6bab86cff963d2d9953e26d46be96c0f3b7a`, its time in
`joblog-146420925197.time`). So no test is named. In place of the log, the API's records, each
listed with its SHA-256 in its directory's `SHA256SUMS`:

- The job record
  (`~/selfhost-fix-dotted-note-20261206/evidence/queue-47756486508/job-146420925197.json`, SHA-256
  `456a0643b4708cfc6d6615919af07bc4e09436a264e44d2fd56e3a0f9ba9497d`, the same bytes when read again
  at 12:24:04Z, `~/selfhost-findings7-20261207/evidence/g-reads/job-146420925197.json`): conclusion
  `cancelled`; steps 1 to 5 `success`, the fifth ending at 05:28:17Z; step 6 started at 05:28:17Z,
  `in_progress`, with no completion time; steps 7 and 8, the two captures after the suite, and the
  post steps 15 and 16, `pending`.
- Its check run's annotations
  (`~/selfhost-fix-dotted-note-20261206/evidence/queue-47756486508/annotations-146420925197.json`,
  SHA-256 `ec495852fcc5f1d17d03bf64b7a2d5888150db65083f1347133ace557461f812`): a failure, "The job
  has exceeded the maximum execution time of 30m0s", and a notice, "Due to capacity constraints, jobs
  targeting macOS arm64 runners may experience longer queue times." Neither reads "The operation was
  canceled."
- The run (`~/selfhost-fix-dotted-note-20261206/evidence/queue-47756486508/run.json`, SHA-256
  `b62f09f513837c99d9c69080833c12fc26fd1722062170c56deeacc2e857b3a7`): attempt 1, `cancelled`; of
  its 46 jobs, 44 `success`, this one `cancelled` and the aggregate `upstroke-ci`, job
  `146434465934`, `failure`. The other eleven macOS legs ran 4 min 18 s (leg 6 of 12) to 9 min 42 s
  (leg 12 of 12), with 11 steps each.
- The aggregate's log as the API serves it, with ANSI escape sequences removed
  (`~/selfhost-findings7-20261207/evidence/g-reads/job-146434465934.ansi-removed.log`, SHA-256
  `196b06658c70ed7f9e4b2dd3dc0d28c6dd4043b8f5e68cb2a90636ccfb02e391`, made from
  `~/selfhost-fix-dotted-note-20261206/evidence/queue-47756486508/job-146434465934.raw.log`): line
  51, `TEST_MACOS_RESULT: cancelled`; lines 46 to 50 and 52, the other results, `success`; line 54,
  `TEST_MACOS did not succeed: cancelled`.

## The same tree passed

Three runs checked out a commit with the entry's tree, `736ef82d`: two checked out `38d391e7`,
GitHub's pull-request merge of `76a12a92` into `00a131a7`, and one the next queue entry, `455eb422`,
which became #484's merge commit (both commits read in this clone,
`~/selfhost-findings7-20261207/evidence/g-reads/git-reads.txt`). Each ran leg 2 of 12 to `success`,
11 steps, on image `macos-26-arm64` version `20261130.0538.1` (log lines 17-18). Their logs as the
API serves them, with ANSI escape sequences removed, are in
`~/selfhost-findings7-20261207/evidence/g-reads`, made from the raw copies in
`~/selfhost-fix-dotted-note-20261206/evidence/r225-scratch/note`; none holds a `FAILED` line or a
`panicked at` line.

- Run `47749204546` (`pull_request`), job `146398071301`, runner `GitHub Actions 1000020649`,
  04:26:14Z to 04:29:12Z, its suite step 04:26:23Z to 04:28:50Z. Log
  `job-146398071301.ansi-removed.log`, SHA-256
  `22e8286328d7f338855e17ca6af215a807770a49ff7b541983acbc8a8e652462`: line 107,
  `HEAD is now at 38d391e Merge 76a12a92fa6364e08c6d6e952c4114a422b99b2c into 00a131a749a67fe84313d6bc193a6bc0103882ef`;
  line 389, `running 115 tests`; line 519,
  `test result: ok. 113 passed; 0 failed; 2 ignored; 0 measured; 4383 filtered out; finished in 85.07s`.
- Run `47753027584` (`pull_request`), job `146410034565`, runner `GitHub Actions 1000020670`,
  04:59:31Z to 05:06:17Z, its suite step 04:59:44Z to 05:05:45Z. Log
  `job-146410034565.ansi-removed.log`, SHA-256
  `4640af40f9132a2f00c631483e2a202fa2e5a30b1b00f4ead222138c70b9c78c`: line 107, the same checkout;
  line 389, `running 115 tests`; line 516,
  `test engine::topology::coordinator::tests::interleaving::every_provisional_reservation_converts_at_its_first_append_under_seeded_permutations has been running for over 60 seconds`;
  line 521, 113 passed, 0 failed, 2 ignored, `finished in 196.07s`.
- Run `47763472579` (`merge_group`), job `146443165272`, runner `GitHub Actions 1000020774`,
  06:24:20Z to 06:32:32Z, its suite step 06:24:32Z to 06:31:55Z. Log
  `job-146443165272.ansi-removed.log`, SHA-256
  `6ac7cac968779e28d562bead1b4f0f16235e35f83faed363a4ba2a5d783877a9`: line 111,
  `455eb422a62df671b0d57eb22d9996294955ba94`, the commit checked out; line 390, `running 115 tests`;
  line 460,
  `test engine::tests::a_schema_4_run_runs_two_workers_at_once_and_the_configured_slot_limits_bound_them has been running for over 60 seconds`;
  line 522, 113 passed, 0 failed, 2 ignored, `finished in 217.50s`.

## What is and is not established

- **Established:** GitHub ended the leg `cancelled` 35 min 0 s after its start, past its 30-minute
  limit; its suite step started at 05:28:17Z and the job record gives that step no end; GitHub
  served no log for the job at any of the five saved reads, the last at 2026-12-07T12:13:02Z; the
  aggregate failed as its dependent. The same tree passed leg 2 of 12 three times on 2026-12-07, its
  suite step taking 2 min 27 s, 6 min 1 s and 7 min 23 s.
- **Not established:** what the suite step ran or printed, which test was running at the limit, and
  that no test hung or failed.
- No test is named, so no sighting is recorded in an open finding: a sighting goes to the finding
  whose test, assertion and message it matches (`findings/PROCESS.md:906` at `455eb422`), and this
  red has none.
- The API's records do not show what the runner did between 05:28:17Z and the job's end, or which
  image version it ran.
- *Inferred, not established:* the runner stopped reporting to GitHub during the suite step.
- *Inferred, not established:* the suite step was still running at the limit, and neither its
  cancellation nor its log reached GitHub.
- These readings are not exhaustive.
- **Not established: the rate.**
- `PR320-R7-MACOS-SIGTTOU-STRANDED` records a `test (macos-latest)` job, `123226497738` on
  2026-10-29, whose annotations read `The job has exceeded the maximum execution time of 30m0s`
  and then `The operation was canceled`
  (`findings/P3_portability_202609241645_sigttou-left-the-supervised-tree-stranded-on-macos.md:86-91`
  at `486a43f5`).
- `CI-MACOS-HOSTED-LEG-ENDED-AT-ITS-LIMIT-WITH-NO-STEP` records a hosted macOS leg, job
  `140807181395` on 2026-11-28, that GitHub cancelled 35 min 1 s after its start with `steps` empty
  (`findings/P3_liveness_202611280741_a-hosted-macos-leg-ended-at-its-limit-with-no-step-and-no-log.md:37-40`
  at `455eb422`), and two suites at their limit whose step was `cancelled`, 30 min 10 s and 30 min
  12 s from start to end (lines 91-95).

## What the change that takes this up should do

Keep the leg's pinned shard time limit (20 minutes after PR #543's build-once archive move; 30
minutes at the time of this sighting) and every test the leg runs, with no retry, skip or weaker
assertion.
Make observable what a leg's suite step had printed, when GitHub serves no log for the leg.
