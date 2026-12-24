---
id: SIGNALLED-STOP-DROPS-REPORTED-SPEND
severity: P1
disposition: deferred
category: correctness
pr: 809
reviewed_sha: 5774d00166445393dd302b44d43c5b3bb9216ac8
location: src/agent/proc.rs:2346
provenance: pre_existing
first_bad: 5cd8747ab72b0bc2005d0bff0fe3b39313b786bf
guard: deferred: a stop by SIGINT, SIGTERM, SIGHUP or SIGQUIT has to write the prices the engine has already read before the process ends
---

## Failure sequence

A run with a budget is working. An attempt's worker has returned, and the engine has read the price the worker reported. The
attempt's gates or reviews are still running. The operator presses Ctrl-C, or sends SIGTERM, SIGHUP or SIGQUIT.

The signal monitor kills the agents' process groups, restores the signal's default action and raises the signal again. The
process ends there. Nothing tells the coordinator to shut down first, so nothing writes the price to the event log. After a
resume the attempt is interrupted, its price is in no record, and the run counts nothing for it. The run can then go past its
budget by what the attempts in flight had already cost. The total is marked as a lower bound, so `status` shows that something
is missing, but the budget check cannot see how much.

The same happens to the prices of the reviews that had returned, and to those of a merge check: its record,
`merge_verification_charged`, is also written only when the integration or the command ends in order.

## Where the price is when the signal comes

Read in the code at `5774d001`:

- An agent's output is collected while its process runs on the host (`src/agent/proc/drain.rs`), and after the container has
  ended in a container (`src/runner/container.rs`, `collect`). A price is looked for only in the complete output, after the
  process has returned (`src/engine/topology/attempt.rs`, `attempt_body`). Of the four agents only Claude Code
  reports one.
- The attempt's own thread then keeps the price in memory. The coordinator gets it with the attempt's last message
  (`src/engine/topology/coordinator/spawn.rs`, `spawn_attempt`), after the gates and the reviews, and writes it after that.
- An orderly stop does write it: the coordinator collects the charges of the attempts and of the merge check before it settles
  anything (`src/engine/topology/coordinator/lifecycle.rs`, `finish`). A signal never starts that path. Outside the tests
  nothing sends the coordinator its shutdown message.

A price the engine has not read yet, because the worker is still running or has only just printed it, is lost too. That is
unknown spend, and is not this finding.

## What was seen, and what was not

The sequence above is by reading. Stops with scripted agents on a local test merge agree: 40 stops during a review, 20 by SIGINT
and 20 by SIGTERM, kept no price although the worker's had been read, and the Ctrl-C key itself lost the price in 3 of 3 tries.
In the same series 47 merge checks were cut off by a signal, and none left a `merge_verification_charged`.

All of that was on Linux. macOS and Windows were not run. The source has no console handler for Windows, so the same loss there is
inferred.

The commit in `first_bad` is by reading: it is where a resumed run first stands without the price. The signal monitor is older and
is not the cause. Without it the signal would end the process as well.

## What the change that takes this up should do

On SIGINT, SIGTERM, SIGHUP or SIGQUIT, the monitor first tells the coordinator to shut down, then kills the agents, then waits a
short, fixed time for the charges to be written. The order matters: if the agents die first, the coordinator can take a killed gate
or reviewer for an ordinary failure. The process still ends by the same signal, and a second signal ends it at once. The stop itself
settles no attempt, fails none and starts no work. SIGKILL and a power cut stay unknown spend.

Test it with a real signal: the worker has returned its price and a gate is held; the same with a reviewer held, and with a merge
check. The log holds the charge once, and a resume counts it against the ceiling.
