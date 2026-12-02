---
id: PR458-OBSERVER-ACQUIRES-LOCK
severity: P2
disposition: deferred
category: liveness
pr: 458
reviewed_sha: ba9669fc4ecc3e41697ffb1ea719ffa35578d690
location: src/amend.rs:64
provenance: pre_existing
first_bad:
guard: a fix of its own in the liveness probe
---

# Reading a run's liveness takes the cleanup lock it reads

## Failure sequence

1. A run is idle: no process holds its lock.
2. A reader asks whether the run is live: master's `status`, or `upstroke amend --dry-run`, through
   the same observer.
3. The observer probes liveness twice, and each probe, finding the run's lock free and the run's
   `cleanup.lock` present, able to be opened for reading and writing and held by no other process,
   takes and releases an exclusive `flock` on it.
4. A concurrent probe in that window reads the run as live, or a writer starting in it refuses
   (pair 2).

Witnessed on master `b6605ce7` by #458's lane with `strace -f -yy -e trace=flock`: `status` on an
idle run, whose `cleanup.lock` existed, could be opened for reading and writing and was held by no
other process, exits 0 after two `flock(LOCK_EX|LOCK_NB)` and two `flock(LOCK_UN)` calls on
`cleanup.lock`, each returning 0, and #458's dry run makes the same four calls, each returning 0
(`~/selfhost-amend-dryrun-20261130/evidence/triage-1/cli/strace-master.txt`
and `strace-head.txt`, with `SHA256SUMS`). Raised by #458's first review pair at `ba9669fc`,
`https://github.com/sourcemaps/upstroke/pull/458#issuecomment-7294588010` (frontier),
`https://github.com/sourcemaps/upstroke/pull/458#issuecomment-7294588621` (its JSON verdict) and
`https://github.com/sourcemaps/upstroke/pull/458#issuecomment-7294589097` (regression lens); the
regression lens of the second pair added the refusing writer (its row C, at `9de2123d`). Step 4 was
read, not run. #458's
ledger, merged with it as `39d97d6f`, carries it `deferred` as master's own.

## On master

At `ee38957d`, `observe` calls `rundir::is_running` before and after its read
(`src/engine/topology/observe.rs:104`, `:107`). `is_running` (`src/rundir.rs:2673`), when the run's
lock is free, asks `is_held` (`:2825`), which opens `cleanup.lock` for reading and writing and takes
`flock(LOCK_EX | LOCK_NB)` (`:2835`), then releases it. Its doc comment says the probe
"momentarily" tries the exclusive side of the cleanup lease. A writer starting while a probe holds
it reads the lease as held and refuses with "still has a process of its own alive"
(`src/rundir.rs:2279-2291`).

## What the change that takes this up should do

Answer whether the cleanup lease is held without taking it, so that a read of liveness cannot make
another probe read the run as live or make a starting writer refuse; with a test in which a probe
and a second probe, or a probe and a starting writer, overlap. `PR458-UNCERTAIN-LOCK-REPORTED-LIVE`
is filed with this fix.
