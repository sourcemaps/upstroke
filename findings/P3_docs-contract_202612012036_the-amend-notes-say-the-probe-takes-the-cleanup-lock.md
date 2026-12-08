---
id: PR463-CLEANUP-LOCK-ACQUISITION
severity: P3
disposition: deferred
category: docs-contract
pr: 463
reviewed_sha: 9e761beaf35f58c7de5ed099e58a21993c1f7a36
location: docs/internals/amend.md:60
provenance: introduced_by_feature
first_bad: PR463-CLEANUP-LOCK-CONTENTION
guard: the next change to these notes, which says the probe tries the cleanup lock and can fail to take it; no test pins the sentence
---

# The amend notes say the liveness probe takes the cleanup lock

## Failure sequence

1. A run's lock is free while a surviving child holds the cleanup lock shared, or the cleanup lock
   file is read-only.
2. With the cleanup lock held shared, the probe's exclusive try on it fails without waiting; with
   the file read-only, the probe's open for reading and writing fails and it tries no lock.
3. The probe reports the run live and holds no lock, where the notes say it takes the exclusive
   side of the cleanup lock.

Witnessed by #463's lane on its head: a child holding the cleanup lock gives `is_running=true`,
both free gives false, and a read-only cleanup lock gives true (`witness-head-1.log` in
`~/selfhost-amend-docs-20261201/evidence/triage-1`). Raised by #463's review pair at `9e761bea`,
`https://github.com/sourcemaps/upstroke/pull/463#issuecomment-7303894766` and
`https://github.com/sourcemaps/upstroke/pull/463#issuecomment-7303895199` and
`https://github.com/sourcemaps/upstroke/pull/463#issuecomment-7303896106` (frontier, its JSON
verdict, regression lens); the lane's triage
`~/selfhost-amend-docs-20261201/evidence/triage-1/table.md`, with `SHA256SUMS`. #463's ledger,
merged with it as `830403f5`, carries it `deferred` under the owner's exception of 2026-11-27. The
code the sentence describes is master's (`master-vs-head-code.txt` there: no path under `src`
differs). The regression lens's id for it, `PR463-CLEANUP-LOCK-CONTENTION`, is the `first_bad`
above. The probe's taking of the lock is itself `PR458-OBSERVER-ACQUIRES-LOCK`; this finding is the
sentence only.

## On master

At `ee38957d`, `docs/internals/amend.md:61-64` says the probe "takes the exclusive side of the run's
cleanup lock without waiting and releases it at once"; `is_held` (`src/rundir.rs:2825`) answers true
without taking it when another process holds it, or when the file exists and cannot be opened for
reading and writing, in which case it tries no lock (`:2827-2833`); a missing file answers false.

## What the change that takes this up should do

Say that the probe tries the cleanup lock and can fail to take it. The lane's proposed text: "...
when the run's lock exists and no process holds it, the probe tries the exclusive side of the run's
cleanup lock without waiting and releases it at once if it took it; a cleanup lock another process
holds, even shared, or an existing one it cannot open for reading and writing, reads as a live run
and is not taken; a missing one reads as no live run."
It is a notes change only.
