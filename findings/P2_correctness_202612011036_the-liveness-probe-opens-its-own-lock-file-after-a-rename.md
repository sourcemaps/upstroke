---
id: PR464-SELF-PROBE-CAN-DROP-RUN-LOCK
severity: P2
disposition: deferred
category: correctness
pr: 464
reviewed_sha: af67d276c22ce92ce1e3ba6dc543593cf26f17a7
location: src/rundir/locks.rs:442
provenance: pre_existing
first_bad:
guard: the change that makes the liveness probe know its own process's lock whatever path it is given
---

## Failure sequence

On Unix, a process holds a run's lock, and the run directory or a directory above it is renamed. The claim was recorded under the path the directory had when the lock was taken. The process then calls `is_running` with the run directory's new path: the lookup misses, the probe opens `run.lock` and closes it, and it answers that the run is not running. The kernel releases the lock, nothing reports it, and another process can acquire the run while the first still holds its `RunLock`. The probe is given only the run directory: no lock file is handed over and no link is planted.

## What the change that takes this up should do

First read whether production reaches it. The startup scan probes every committed run, its own included (`src/engine/topology/startup.rs:447-448`), so what remains is whether a rename during the hold can be followed by such a probe in the same process. If it can, regrade this before anything else. Then make the probe know a lock its own process holds whatever path it is given, with a test that renames the directory above a held run and probes the new path. The paragraph on lock files in `design/15` changes in the same pull request.
