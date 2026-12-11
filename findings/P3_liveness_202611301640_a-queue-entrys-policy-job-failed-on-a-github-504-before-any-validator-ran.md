---
id: GATE-PR-POLICY-QUEUE-ENTRY-FAILED-ON-A-GITHUB-504
severity: P3
disposition: deferred
category: liveness
pr: 449
reviewed_sha: 1e2c354992dca64983e1f99002aaa6119b8bddd1
location: .github/workflows/pr-policy.yml:70
provenance: undetermined
first_bad:
guard: a recurrence, or the change that makes the step say which read failed and with what status
---

# A queue entry's policy job failed on a GitHub 504 before any validator ran

## Failure sequence

1. #449, at its head `1e2c3549`, enters the merge queue at 2026-11-29T12:30:20Z. The entry commit
   `b7c7f6c7` has the parents `f71d591a` and `1e2c3549` and the tree `7103deb5`.
2. Run `46262642910` (`Pull request policy`, `merge_group`) starts job `141345552585`,
   `upstroke-pr-policy`. Its step 3, `Resolve the pull request under review`, runs a script that
   holds four `gh pr view` reads of the pull request, one each for its title, body, head and
   head branch (`.github/workflows/pr-policy.yml:70-73`), in a shell started with `-e -o pipefail`
   (log line 178).
3. Log line 189: `HTTP 504: 504 Gateway Timeout (https://api.github.com/graphql)`. Line 190:
   `##[error]Process completed with exit code 1.`
4. Step 3 ends `failure`. Steps 4 and 5, `Validate title, evidence sections, and finding ledger`
   and `Validate the head branch name`, are `skipped`. The run concludes `failure`, and #449 leaves
   the queue at 12:31:10Z.

## What the step runs

At `f71d591a`, the entry's first parent (#449 changes no path under `.github/`),
`.github/workflows/pr-policy.yml:66-69` take the pull request's number from the queue ref on a
`merge_group` event; `:70-73` make the four reads, each once; `:77-80` require the entry's second
parent to be the head the API names; `:87-88` require a head and a head branch. The job's limit is
`timeout-minutes: 5` (`:40`).

## The sighting

| run | job | platform | date | pull request | checkout |
|---|---|---|---|---|---|
| `46262642910` (`merge_group`), attempt 1 | `141345552585`, `upstroke-pr-policy`, runner `GitHub Actions 1000010915` | a GitHub-hosted `ubuntu-latest` runner, image `ubuntu-26.04` version `20261122.9.1` (log lines 17-18) | 2026-11-29: run created 12:30:39Z; job 12:30:41Z to 12:31:00Z | #449 at `1e2c3549` | `b7c7f6c7` (log line 143), the queue's merge of `1e2c3549` into `f71d591a` |

The job log as GitHub's API serves it, with ANSI escape sequences removed:
`~/selfhost-findings-20261130/evidence/job-46262642910-141345552585.log`, SHA-256
`95a6a5a77b8c1acd6c846a2a5ead3756d3e151de378e148e8890e2111435d30f`. Fetched again on 2026-11-30 at
16:30:47Z, it is byte-identical, raw and stripped, to the copies saved on 2026-11-29 under
`~/selfhost-limit-precedence-20261129/evidence/queue-46262642910/`.

- Line 154 (12:30:46.899Z) opens step 3; lines 159-162 print the script's four reads.
- Line 178: `shell: /usr/bin/bash --noprofile --norc -e -o pipefail {0}`.
- Line 189 (12:30:58.227Z) is the log's only line holding `HTTP `, and line 190 its only
  `##[error]` line. Nothing is printed between line 188, which closes the step's header, and
  line 189.
- The job record: step 3 ran 12:30:46Z to 12:30:58Z and ended `failure`; steps 4 and 5 are
  `skipped`.
- The entry's CI run, `46262642823`, on `b7c7f6c7`, concluded `success`, 46 of its 46 jobs
  `success`, 12:30:39Z to 12:40:25Z.

## The same tree passed

Ruling r134 had the unchanged head enqueued again, at 13:33:17Z. The entry commit `f611260b`
has the same parents and tree as `b7c7f6c7`: `f71d591a`, `1e2c3549`, `7103deb5`.

- Policy run `46268096119` (`merge_group`), attempt 1, 13:33:34Z to 13:33:46Z, concluded `success`.
  Its job `141362532924` checked out `f611260b` (log line 144), and every step succeeded, step 3
  and both validator steps included (job record). Its log,
  `~/selfhost-findings-20261130/evidence/job-46268096119-141362532924.log`, SHA-256
  `7f12a7586c0dca018b7e8179646b41409c2f5a36739665291f74602d5ef7407a`, holds no line with `HTTP `
  and no `##[error]` line; it is byte-identical to the copy saved on 2026-11-29 under
  `~/selfhost-limit-precedence-20261129/evidence/r134-record/`.
- CI run `46268096109`, on `f611260b`, concluded `success`, 46 of its 46 jobs `success`.
- #449 merged at 13:43:09Z; its merge commit is the entry commit, `f611260b`.

## What is and is not established

- **Established:** step 3's shell exited 1 after printing one line, an HTTP 504 from GitHub's
  GraphQL endpoint; neither validator step ran; the same tree's next entry passed every step.
- **Not established:** which read failed; that a second try would have passed.
- The log does not show which of the four reads printed line 189, or whether a read before it had
  succeeded.
- **The rate.** Of the `Pull request policy` runs on the `merge_group` event listed at
  2026-11-29T13:45:33Z (`gh run list` with `--limit 600`, which returned 224), from
  2026-09-06T19:47:38Z to 2026-11-29T13:33:34Z, every conclusion counted: one failed,
  `46262642910`, and 223 succeeded. The listing is saved as
  `~/selfhost-limit-precedence-20261129/evidence/r134-record/policy-merge-group-runs-20261129T134533Z.json`.
- `GATE-PR-POLICY-BODY-EXCEEDS-MAX-ARG-STRLEN`
  (`findings/P2_security-trust_202609142320_pr-policy-skips-its-validations-on-a-large-body.md:16-19`,
  `:28-30`) records the same step stopped by a pull request body over 131072 bytes, with steps 4
  and 5 then skipped.
- The former `PR207-MERGE-GROUP-PATH-UNEXERCISED` record, closed by [PR #504](https://github.com/sourcemaps/upstroke/pull/504), [explained at line 20](https://github.com/sourcemaps/upstroke/blob/a1a224e5c0d57a5fd7a7022e58e91c3d05290299/findings/P3_docs-contract_202609061504_merge-group-path-unexercised-until-ruleset.md#L20) that if a queued entry's policy job fails, "the entry leaves the queue and the fix is a
  follow-up to `pr-policy.yml`".

## What the change that takes this up should do

Keep the job failing when it cannot read the pull request, and keep the entry-head check and both
validators. Make observable which read failed and with what status.
