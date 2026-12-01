---
id: PR458-UNQUOTED-RESUME-ID
severity: P2
disposition: deferred
category: correctness
pr: 458
reviewed_sha: ba9669fc4ecc3e41697ffb1ea719ffa35578d690
location: src/amend.rs:171
provenance: pre_existing
first_bad:
guard: a fix of its own that quotes or refuses such an id wherever a command is printed
---

# A printed resume command carries the run id unquoted

## Failure sequence

1. A run whose directory and header agree on the id `review copy` stops.
2. The advice prints the id unquoted: `upstroke resume review copy`.
3. A shell splits it into two words; and an id holding quotes, once the shell strips them, reaches
   another run (pair 2).

Witnessed on master `b6605ce7` by #458's lane: `status 'review copy'` on an interrupted run prints
`    upstroke resume review copy`
(`~/selfhost-amend-dryrun-20261130/evidence/triage-1/cli2/idspace-int-master.txt`, with
`SHA256SUMS`); the quote-stripping form, an id ending `ZT'JR'` whose printed command reaches the
canonical run through a shell, on #458's head and on master's `status`
(`~/selfhost-amend-dryrun-20261130/evidence/triage-3/quoted-id-witness.txt`). Raised by #458's
first review pair at `ba9669fc`,
`https://github.com/sourcemaps/upstroke/pull/458#issuecomment-7294588010` (frontier),
`https://github.com/sourcemaps/upstroke/pull/458#issuecomment-7294588621` (its JSON verdict) and
`https://github.com/sourcemaps/upstroke/pull/458#issuecomment-7294589097` (regression lens), and
again by its second (row B). #458's ledger, merged with it as `39d97d6f`, carries it `deferred` as
master's own.

## On master

At `ee38957d` the id reaches a copyable command raw in `src/status/render.rs:40`,
`src/engine/topology/observe.rs:261`, `src/main.rs:458`, `src/engine/report.rs:877`
(`budget_resume_command`) and `src/amend.rs:102`. The terminal line builder escapes control
characters only, so a space or a quote passes as it is.

## What the change that takes this up should do

Quote the id for a shell, or refuse to print a command for an id that is not canonical, wherever a
command is printed, through one function; with a test of an id holding a space and of one holding
quotes.
