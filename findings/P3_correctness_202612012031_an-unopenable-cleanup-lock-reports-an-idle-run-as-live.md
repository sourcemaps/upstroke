---
id: PR458-UNCERTAIN-LOCK-REPORTED-LIVE
severity: P3
disposition: deferred
category: correctness
pr: 458
reviewed_sha: ba9669fc4ecc3e41697ffb1ea719ffa35578d690
location: src/amend.rs:134
provenance: pre_existing
first_bad:
guard: filed with the liveness probe's fix
---

# An unopenable cleanup lock reports an idle run as live

## Failure sequence

1. An idle run's `cleanup.lock` is read-only.
2. The probe cannot open it for writing.
3. Liveness answers true.
4. The run is reported live: master's `status` says "running now (another process holds this run)".

Witnessed on master `b6605ce7` by #458's lane with `cleanup.lock` at mode 0444
(`~/selfhost-amend-dryrun-20261130/evidence/triage-1/cli/rocleanup-master.txt`, with `SHA256SUMS`).
Raised by #458's first review pair at `ba9669fc`,
`https://github.com/sourcemaps/upstroke/pull/458#issuecomment-7294588010` (frontier),
`https://github.com/sourcemaps/upstroke/pull/458#issuecomment-7294588621` (its JSON verdict) and
`https://github.com/sourcemaps/upstroke/pull/458#issuecomment-7294589097` (regression lens); #458's
ledger, merged with it as `39d97d6f`, carries it `deferred` as master's own.

## On master

At `ee38957d`, `is_held` (`src/rundir.rs:2825`) opens `cleanup.lock` for reading and writing; any
error but a missing file answers true (`Err(_) => return true`), by its comment to keep liveness
fail-closed. The answer cannot tell "held" from "could not look".

## What the change that takes this up should do

With the liveness probe's fix (`PR458-OBSERVER-ACQUIRES-LOCK`): say that liveness could not be
read, where it could not, rather than that another process holds the run; with a test on a
read-only `cleanup.lock`.
