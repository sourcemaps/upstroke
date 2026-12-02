---
id: PR463-READ-ERROR-SKIPS-AFTER-PROBE
severity: P3
disposition: deferred
category: docs-contract
pr: 463
reviewed_sha: 9e761beaf35f58c7de5ed099e58a21993c1f7a36
location: docs/internals/amend.md:59
provenance: introduced_by_feature
first_bad:
guard: the next change to these notes, which says a read error ends the attempt before the second probe; no test pins the sentence
---

# The amend notes say the probe runs after an attempt whose read failed

## Failure sequence

1. The log disappears after the observer's schema check.
2. The stable read probes liveness, then its first read of the log fails.
3. The attempt ends with the error before the second probe, where the notes say the probe runs
   before and after each attempt at a stable read.

Steps 2 and 3 were witnessed by #463's lane on its head under `strace`: one exclusive try and one
release on the cleanup lock, then `events.jsonl` not found and no further try (`witness-head-2.log`
in `~/selfhost-amend-docs-20261201/evidence/triage-1`). Step 1 was read, not run: the witness
creates only `run.lock` and `cleanup.lock` and calls the stable read on an `events.jsonl` that does
not exist (`witness-head.diff:50-53` there). Raised by #463's review pair at `9e761bea`,
`https://github.com/sourcemaps/upstroke/pull/463#issuecomment-7303894766` and
`https://github.com/sourcemaps/upstroke/pull/463#issuecomment-7303895199` and
`https://github.com/sourcemaps/upstroke/pull/463#issuecomment-7303896106` (frontier, its JSON
verdict, regression lens); the lane's triage
`~/selfhost-amend-docs-20261201/evidence/triage-1/table.md`, with `SHA256SUMS`. #463's ledger,
merged with it as `830403f5`, carries it `deferred` under the owner's exception of 2026-11-27. The
code the sentence describes is master's (`master-vs-head-code.txt` there: no path under `src`
differs).

## On master

At `ee38957d`, `docs/internals/amend.md:62-63` says the probe runs "before and after each attempt at
a stable read of the log"; `stable_read` (`src/engine/topology/observe.rs:102`) reads the log twice
with `?` between its two probes (`:104-107`).

## What the change that takes this up should do

Say that a read error ends the attempt before the second probe. The lane's proposed text: "... takes
one on Unix: before each attempt at a stable read of the log, and after it when both reads succeed,
..." That text keeps the claim that the probe takes the lock on Unix, which
`PR463-CLEANUP-LOCK-ACQUISITION` corrects in the same sentence (`docs/internals/amend.md:61-64` at
`ee38957d`), so the two corrections must be one notes change. It is a notes change only.
