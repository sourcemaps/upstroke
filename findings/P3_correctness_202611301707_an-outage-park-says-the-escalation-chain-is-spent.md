---
id: ENGINE-OUTAGE-PARK-SAYS-THE-ESCALATION-CHAIN-IS-SPENT
severity: P3
disposition: deferred
category: correctness
pr:
reviewed_sha: f1edf5c2894d845d6b5a18d7461d1f05a71c1c6f
location: src/engine/coordinator.rs:1403
provenance: pre_existing
first_bad:
guard: a fix of its own that words an outage park's question from the deferrals spent and the last refusal, with a test over question_context for a rate_limited failure
---

# A task parked on an account's usage limit is told its escalation chain is spent

## Failure sequence

1. A worker's attempt ends on its account's usage limit. The adapter classifies the outcome
   `RateLimited` (`src/agent/claude.rs:361-368`), and the ladder treats it as an outage
   (`src/ladder.rs:131-138`), which spends no allowance (`:146-148`, consulted at
   `src/engine/topology/run.rs:2696-2701`).
2. While the task's deferrals are under the bound, the ladder answers an outage with a deferral,
   which, for a worker's rate limit, the run turns into a retry on the same rung when another of
   the agent's pools is not recorded as exhausted (`src/engine/topology/run.rs:2715-2726`,
   `:2797-2816`); at the bound the ladder asks `Unblock` (`src/ladder.rs:180-185`).
3. The park question (`src/engine/topology/run.rs:2728-2731`) counts the task's attempts across its
   generations (`:2922-2927`) and takes its text from `question_context`, which, for a failure
   other than a review input too large or opaque (`src/engine/coordinator.rs:1373-1391`) and a
   question other than `Clarify`, says "Nothing further can move this task: {} attempt(s) across {}
   rung(s) all failed, and the escalation chain is spent" (`src/engine/coordinator.rs:1400-1406`).
4. The run's summary writes the task's trail as the tier, its count and the last attempt's verdict
   (`src/engine/report.rs:77-101`): `frontier×4 failed` in three of the parks below and
   `frontier×6 failed` in the fourth.
5. So a task parked at the deferral bound, with no allowance spent by its outages, is told its
   escalation chain is spent.

## Four parks

Run on the kits' engine, by each run's event log and run log (copies, with their SHA-256 in
`SHA256SUMS`, under `~/selfhost-findings-20261130/evidence/engine-runs/`). Every attempt named
ended with the failure kind `rate_limited`, origin `worker`, and a reason beginning
"pool rate-limited: You've hit your 5-hour limit".

| run | task | last limited attempt, its event line | the question's text, its run-log line |
|---|---|---|---|
| af1, run `01M8M1YDFSCGRHE5JKRHDB671V`, 2026-11-29 | `amend-fold-tests-a` | `:34`, 17:07:33Z, after limited attempts at `:22`, `:26` and `:30` | `:10`: "4 attempt(s) across 1 rung(s) all failed, and the escalation chain is spent" |
| l2repair1, run `01M8M45TPC2T39ZCWAHMHGSC6V`, 2026-11-29 | `move-read-outside-removals` | `:16`, 17:11:48Z, after `:4`, `:8` and `:12` | `:7`: "4 attempt(s) across 1 rung(s) all failed, and the escalation chain is spent" |
| af1c, run `01M8M1YDFSCGRHE5JKRHDB671V`, 2026-11-30 | `amend-design` | `:90`, 13:12:29Z, after `:78`, `:82` and `:86` | `:17`: "4 attempt(s) across 1 rung(s) all failed, and the escalation chain is spent" |
| l2repair1c, run `01M8M45TPC2T39ZCWAHMHGSC6V`, 2026-11-30 | `move-read-outside-removals` | `:28`, 13:12:31Z | `:9`: "6 attempt(s) across 1 rung(s) all failed, and the escalation chain is spent" |

These runs used the kits' engine binary, `~/selfhost-amend-fold-20261129/bin/upstroke` (SHA-256
`5704252a5253854362707e689bf02912954920a2af48ae8813386394c8ab1ba7`, the same in the audit-rename
kit); `upstroke --version` prints `upstroke 0.1.0`, and no kit this record's lane read records the
commit it was built from. Their event logs hold no `pool_exhausted` event, which
`src/engine/topology/run.rs:2766-2782` at `f1edf5c2` appends for a worker's rate-limited attempt
whose pool the run has not yet recorded as exhausted (`src/capacity.rs:462-501`). Not established:
that an engine built from `f1edf5c2` reaches this park on the same limit.

**How each step is known.** The failure sequence is read at `f1edf5c2`, not run. The four parks
are run, on the kits' engine, as above.

## Why P3 correctness

Graded by ruling r150.

## What the change that takes this up should do

- Word an outage park's question from the deferrals spent and the last refusal.
- Test `question_context` for a `rate_limited` failure.
