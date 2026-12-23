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
guard: the change that has the thread driving a run catch a panic and record every charge it holds
---

## Failure sequence

Established by reading, not by a run.

A program embeds this crate and hands it an adapter source whose `shared` returns nothing, so the
run uses the driver that runs one attempt at a time. The built-in adapters are shared at every
width, so nothing else reaches the gap in that driver.

1. `step` creates the attempt's `AttemptSpend` and passes it to `judge_inline`. The worker reports
   its price, and the spend holds it.
2. An adapter then panics, for example in a review pass of the same attempt.
3. The panic leaves `step`, and the spend goes with it. `attempt_ended`, which would charge it, does
   not run, so the log gets no `attempt_charged`, and a resume does not count the price against the
   run's ceiling.

A retry in the same function does the same. So does the inline verification, `verify` in
`src/engine/topology/run/verification.rs`: its `SpendAccount` is a local that the panic drops, so no
`merge_verification_charged` records its passes.

The concurrent driver has the same gap on its own thread. For each dispatch and retry it calls the
adapter's `build` there (`prepare_attempt` in `src/engine/topology/run/attempts.rs`), outside the
two places that catch a pipeline's panic. A panic there skips `Coordinator::finish`. `Drop` then
cancels the other attempts and collects nothing, so what they and an open merge verification had
reported is not charged. With the built-in adapters, only a bug in an adapter or the engine reaches
this.

## What the change that takes this up should do

Have the one-at-a-time driver catch the panic with the account outside, as the concurrent one does
in `spawn_attempt` and `spawn_verification`: the panic becomes the pipeline's error, and the spend
is charged before that error ends the step.

The change should end such a panic the way an error ends: in the concurrent driver, through
`Coordinator::finish`.
