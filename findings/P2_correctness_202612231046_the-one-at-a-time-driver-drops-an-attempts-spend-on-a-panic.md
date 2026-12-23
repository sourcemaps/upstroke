---
id: PR809-INLINE-PANIC-SPEND
severity: P2
disposition: deferred
category: correctness
pr: 809
reviewed_sha: 5774d00166445393dd302b44d43c5b3bb9216ac8
location: src/engine/topology/run.rs:258
provenance: introduced_by_feature
first_bad:
guard: the change that has the one-at-a-time driver catch a pipeline's panic
---

## Failure sequence

Established by reading, not by a run.

A program embeds this crate and hands it an adapter source whose `shared` returns nothing, so the
run uses the driver that runs one attempt at a time. The built-in adapters are shared at every
width, so nothing else reaches this.

1. `step` creates the attempt's `AttemptSpend` and passes it to `judge_inline`. The worker reports
   its price, and the spend holds it.
2. An adapter then panics, for example in a review pass of the same attempt.
3. The panic leaves `step`, and the spend goes with it. `attempt_ended`, which would charge it, does
   not run, so the log gets no `attempt_charged`, and a resume does not count the price against the
   run's ceiling.

A retry in the same function does the same. So does the inline verification, `verify` in
`src/engine/topology/run/verification.rs`: its `SpendAccount` is a local that the panic drops, so no
`merge_verification_charged` records its passes.

## What the change that takes this up should do

Have that driver catch the panic with the account outside, as the concurrent one does in
`spawn_attempt` and `spawn_verification`: the panic becomes the pipeline's error, and the spend is
charged before that error ends the step.
