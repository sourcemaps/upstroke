---
id: ATTEMPT-PAID-REVIEW-CHARGED-NOWHERE-WHEN-THE-JUDGEMENT-FAILS
severity: P1
disposition: deferred
category: correctness
pr: TBD
reviewed_sha: 417e4a4dbe5d032c1d4877d66a420ff3ad22a03f
location: src/engine/topology/attempt.rs:637
provenance: pre_existing
first_bad: PR8-R2-SPEND-REPLAY — the same failure direction on the attempt path rather than the integration terminal
guard: an event that records what an attempt had reported when it ends without a record, with the same totals live and replayed
---

## Failure sequence

The defect is wider than this record first said: it is not only a review pass that is lost, but
everything a schema-4 attempt has reported, the worker's price included. That spend reaches
`Spend` only through the `AttemptRecord` written in `attempt_finished` or `candidate_prepared`.

    an attempt's worker returns, reporting its price
    -> the command ends before that record is appended: a snapshot cannot be made, a judgement
       fails, or a cancelled attempt is discarded
    -> the resume settles the attempt `attempt_interrupted`, which carries no cost
    -> the price is in neither the live total nor the replayed one, so `max_usd_per_run` and
       `max_usd_per_task` admit the next worker as if it had not been spent

Witness, on an unfixed master at `7af5db59d680bb39d98666c2fc49919b82ee08c0`: two tasks at width 2,
a snapshot refused every time, a run ceiling of $1.00 given again on every resume, and a fake
worker reporting $0.25 per attempt. The first run started 2 attempts; the resumes brought the count
to 4, 6, 8, 10, 12 and, after the sixth, 14, of which 12 are recorded as interrupted. The counted
total was $0.00 throughout and the ceiling never stopped the run.

The limit of that witness: the prices come from fake workers. It shows what the engine does with a
price it was told, not what a real agent costs.

Severity is P1 because a stated spending ceiling is passed without bound, across resumes, by costs
that were reported and known.

## What the change that takes this up should do

Record, in an event, the spend an attempt had reported when it ends without an `AttemptRecord`, and
make the live total and the replayed total agree on it, so the ceilings count it in the same
incarnation and after any resume.
