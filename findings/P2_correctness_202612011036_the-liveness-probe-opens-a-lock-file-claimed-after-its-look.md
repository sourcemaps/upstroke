---
id: PR464-LIVENESS-PROBE-CAN-DROP-CONCURRENT-RUN-LOCK
severity: P2
disposition: deferred
category: correctness
pr: 464
reviewed_sha: af67d276c22ce92ce1e3ba6dc543593cf26f17a7
location: src/rundir/locks.rs:442
provenance: pre_existing
first_bad:
guard: the change that makes the liveness probe's look and its open one step against acquire
---

## Failure sequence

On Unix, one thread calls `is_running` for a run directory while another thread of the same process calls `RunLock::acquire` for it. The probe finds no claim and lets the claims set go; the other thread records its claim and takes the lock; the probe then opens `run.lock` and closes it. The kernel releases the lock just taken, nothing reports it, and another process can acquire the run while the first still holds its `RunLock`. No lock file is handed over and no link is planted. It is a matter of timing: a loop of probes on one thread against an acquire on another loses the lock in a small share of tries.

## What the change that takes this up should do

First read whether production reaches it: whether any process probes a run that another of its threads is acquiring. The acquirers are `src/engine/coordinator.rs:187`, `src/engine/resume.rs:162`, `src/engine/topology/create.rs:2127` and `src/engine/topology/recover.rs:272`. If one does, regrade this before anything else. Then make the probe's look and its open one step against `acquire`, so that no claim can land between them, with a test that holds the probe between the two by a hook, not by timing. The paragraph on lock files in `design/15` changes in the same pull request.
