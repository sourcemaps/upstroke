---
id: PR458-PREVIEW-DROPS-CALLER-RUN-LOCK
severity: P2
disposition: accepted-risk
category: correctness
pr: 458
reviewed_sha: ba9669fc4ecc3e41697ffb1ea719ffa35578d690
location: src/rundir/locks.rs:496
provenance: pre_existing
first_bad:
guard: none in the readers; only another lock closes it, and design/15 states the contract
---

## Failure sequence

A process holds a run's lock or a worktree's lock, on Unix an `fcntl` record lock. It is handed that lock file as a path to read, as the plan path of `validate::run` or the edit file of `amend::dry_run`, or it reads a file linked to it. The read opens a second descriptor for the file and closes it. The kernel releases the process's lock on that file, nothing reports it, and the lock no longer refuses another process while the first is still driving.

## What the change that takes this up should do

Change the lock, not the readers. A refusal in the readers was specified and read against master: the same hold is released through gate derivation's read of `package.json`, `connect`'s read of the pools file, a log tail, the run-directory census and the liveness probe of another run, wherever one of those files is a link to the lock file (for the census, a hard link: it does not open an event log that is a symbolic link), and a record of held locks kept by path is wrong once a run directory is renamed. A lock that belongs to the open file description survives every such close, and a forked child inherits it, which the notes on the lock in `src/rundir.rs` reject on a measurement.

Graded P2, down from the review's P1: by these routes the failure needs the holder to be handed its own lock file, or a link to it planted in what the holder reads. The liveness probe's own two routes need neither and are filed apart (`PR464-LIVENESS-PROBE-CAN-DROP-CONCURRENT-RUN-LOCK`, `PR464-SELF-PROBE-CAN-DROP-RUN-LOCK`). Accepted for the owner, as an exception to the rule that a reproduced finding is fixed, in the pull request that files this.
