---
id: BUDGET-DOES-NOT-COUNT-A-TIMED-OUT-ATTEMPT
severity: P3
disposition: deferred
category: correctness
pr: 473
reviewed_sha: 1cd1f3df4ca2cb2f667c05be7f9ddd5dee56a9ca
location: src/engine/topology/select.rs:34
provenance: pre_existing
first_bad:
guard: an engine test whose fake agent is killed at the attempt wall clock after spending, asserting that the run's recorded spend counts that attempt or that the run-end report marks it unpriced
---

# No budget counts an attempt that ends at its wall clock without a price

## Failure sequence

1. An attempt's agent session spends, runs to the attempt's wall clock and is killed before it
   prints its JSON result payload.
2. The Claude adapter starts the outcome with `cost_usd: None` (`src/agent/claude.rs:311`) and
   takes a cost only from the JSON result payload on the agent's stdout, `total_cost_usd` or else
   `cost_usd` (`src/agent/claude.rs:324-327`). With no payload printed, the cost stays `None`.
3. The attempt fails as `FailureKind::Timeout` (`src/engine/attempt.rs:474-484`), and its record
   copies the outcome's `None` cost (`src/engine/classify.rs:121`).
4. The run's and the task's spend each add `record.cost_usd.unwrap_or(0.0)` and the review's cost
   (`src/engine/topology/select.rs:33-37`), so the attempt adds $0.00. By the note, the `--budget`
   check reads that sum, so a run's spend, its budget stop and its run-end report all under-read by
   the cost of every timed-out attempt that yielded no price.

Seen on #473's repair run `01M8TWSHPN5T25HF20WA1K9CG4` on 2026-12-02
(`~/selfhost-plan-prompt-20261201/pr1/evidence/progress.md:94-100`). Task `r1-prose-root`'s
generation 0 attempt 1, at max effort, hit the 30-minute wall clock at 10:49:42Z, recorded with
`cost_usd` null and `session_id` null. The run total stood at $26.65 before it and at $31.78 after
the task merged on its $5.13 retry, so the timed-out attempt added nothing. The session's own
transcript puts it at about $7.40, an estimate from its token counts, not a record. The note
`~/selfhost-kit/evidence-unfiled/budget-does-not-count-a-timed-out-attempt.md` records its
`attempt_finished` record as `"duration_ms":1800038,"cost_usd":null,"session_id":null,"usage":null`
with failure kind `timeout`, and the same on that pull request's run 1, task `p1-reply-frame`.

Ruling r194 point 8 rules for #473 that the unpriced timeouts count against neither ceiling, and
its point 9 asks for this note
(`~/selfhost-rulings-20261113/r194-pr473-run-ceiling/decision.md:35-36`).

## On master

The lines are as cited at `d62550f1`. #473's open head `76c8b6f4` changes none of the three files,
so the behaviour is the engine's, whatever the plan runs.

## What the change that takes this up should do

The note leaves the remedy undecided: price the attempt from the session transcript's usage when no
result payload arrives, or mark the attempt unpriced in the run-end report and in `status`, so that
the under-read is visible. Either way, hold it with an engine test whose fake agent is killed at
the attempt wall clock after spending, asserting that the run's recorded spend counts that attempt
or that the run-end report marks it unpriced.
