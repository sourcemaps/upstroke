---
id: PR840-STOP-MISSES-A-PRICE-A-PIPELINE-STILL-HOLDS
severity: P2
disposition: deferred
category: correctness
pr: 840
reviewed_sha: b8cf54fd4fedd3b401d22f970775d24bcfc86f88
location: src/engine/topology/attempt.rs:667
provenance: pre_existing
first_bad:
guard: the change that has a pipeline look at a requested stop before each Git step it makes while it holds a known price
---

## Failure sequence

Established by reading, not by a run.

A pipeline holds the prices its worker and its reviewers have reported, and hands them to the
coordinator only when it returns. The coordinator can record them at a terminating signal only if
that happens within the five seconds the signal monitor waits. Three places let a pipeline go on
with Git work after the signal, with a price in hand:

- **The capture of an attempt.** In `attempt_body`, the worker's price is known, and then
  `capture_tree`, `candidate_diff` and the assessment run. None of them looks at the stop.
- **The next snapshot of a merge verification.** An attempt's snapshot asks the coordinator first
  and is refused after a stop. A verification's does not ask: `snapshot` in
  `src/engine/topology/attempt/judge.rs` calls `snapshot_begin` only for an attempt. So after one
  review has returned with a price, the checkout for the next one is still made.
- **The retries of a registry access.** A pipeline's hooks take the default `registry_pause`, which
  sleeps on the pipeline's own thread. An access that meets a torn registration attempts again for
  up to ten seconds, twice the time the monitor waits.

1. The worker of an attempt, or the first reviewer of a verification, reports its price.
2. SIGTERM reaches Upstroke while one of these three steps runs, and the step takes longer than five
   seconds: a large tree, a slow disk, or a registration that stays torn.
3. The monitor ends the process at its bound. The pipeline has not returned, so no
   `attempt_charged` or `merge_verification_charged` holds the price.
4. After a resume the run's ceiling does not count it, and the run can spend past that ceiling. The
   report marks the total as a lower bound.

Before the signal monitor waited for records, a signal lost every such price at once. What is left
needs a step of more than five seconds.

## What the change that takes this up should do

Have the pipeline look at the stop after the worker's price is known, before each snapshot of a
verification, and before each new attempt of a registry access, and return with its spend instead of
starting the next step. A Git process already under way can still hold the price past the bound, so
the change has to say what it does about that one.

The test it needs holds the capture after the worker has reported, asks for the stop, and finds the
price in the log once and nothing staged. The same for a verification between two reviews, and for a
registration that stays torn.
