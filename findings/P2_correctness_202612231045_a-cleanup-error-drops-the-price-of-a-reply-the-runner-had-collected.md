---
id: PR809-RUNNER-REPLY-DROPPED
severity: P2
disposition: deferred
category: correctness
pr: 809
reviewed_sha: 5774d00166445393dd302b44d43c5b3bb9216ac8
location: src/runner/container/exec.rs:1294
provenance: pre_existing
first_bad: 68ae1946bd95a24cf33ba821bd27f910a4838cbe   # the release; 52fa3151185b40e7bccede5cc0e8154bc06c5e68 for the delivery, 6140c4a8f9f7d3c0d378f5d019253c4e6a7703c4 for the host
guard: the change that lets `RunnerError` carry the output that was collected
---

## Failure sequence

Established by reading, not by a run.

A worker or reviewer process finishes and prints its reply, with its price. The Runner collects the
output, a later step fails, and the Runner returns an error without the output. It happens in three
places:

- **The release of the container.** `collect` succeeded and the release then fails. The match at the
  location above takes `(Ok(_), Err(failure))` and returns the release's error alone.
- **The delivery.** `DockerCli::collect` in `crate::runner::container` has read the streams, and then
  `settle_delivery` fails: the container cannot be observed, or its attached client is unresolved or
  ended badly. The streams are dropped.
- **The host runner.** In `crate::runner::host`, `supervise` has the output of a child that had
  printed its reply, but the stop was requested while it was supervised, so it returns
  `RunnerError::cancelled` and not the output.

`RunnerError` has no place for output, so neither the attempt nor `ask_twice` can read the price and
no `attempt_charged` can hold it. After a resume the run's ceiling does not count it, and the run can
spend past that ceiling. The report marks the total as a lower bound, except where the call that
failed is the second of a review pass and the pass settles with the first call's price
(`PR809-SETTLED-REASK-FLOOR`).

## What the change that takes this up should do

Let `RunnerError` carry the output that was collected, at all three places. The attempt and
`ask_twice` read a price from it, without changing what the error means for the process: its fate,
its cancellation and the outcome that follows from them stay as they are.

The test it needs fails the cleanup after a good collection and finds the price in the charge.
