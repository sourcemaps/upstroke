---
id: RUN-WAITS-FOR-A-PROCESS-SIGKILL-DOES-NOT-END
severity: P2
disposition: deferred
category: liveness
pr: TBD
reviewed_sha: 9bdb7b74eb64e0c6a61d52bea8789528eb6845a6
location: src/agent/proc.rs:2506
provenance: pre_existing
first_bad: 17a2870a891c2164b71ca4327b747d857dce8f37
guard: deferred: the run has to give up on the reaper's answer without giving up the lease the reaper holds
---

## Failure sequence

A command ends, or reaches its time limit, and leaves a process in its group that SIGKILL does not end: one that belongs to
another user (an agent that used `sudo`), or one stuck in the kernel. The cleanup reaper repeats SIGKILL until the group is
empty, without a limit, and the run waits for the reaper's answer, also without a limit. The run then stands still for as
long as that process lives, and prints nothing. The command's time limit does not help, because this wait begins when that
limit has passed.

Design 15 allows one wait without a limit, for a reaper that has acknowledged. For a reaper that has not, it lists a pipe
that ended, a refusal and a request that could not be written. A reaper that says nothing is missing from that list.

## What was measured

Ubuntu, 2026-12-22, unmodified commit 6689b076, a command with a limit of two seconds and a second process held in the
kernel's exit stop, where SIGKILL does not end it: the run was still waiting ten seconds later, in both of two runs, whether
the command had ended by itself or had reached its limit. The same command with nothing held ended at its limit. The run
went on as soon as the held process was let go. The two causes named above come from reading.

## What the change that takes this up should do

Bound the run's own wait for the answer, end the run as it already ends when its reaper fails, name the process group, and
leave the reaper alive with its lease, so that nothing else starts in that checkout before the group is empty.

The repair is planned.
