---
id: PR476-COMPOSED-FROM-PASSES-DIVERGED-COPIES
severity: P3
disposition: deferred
category: correctness
pr: 476
reviewed_sha: 8392ffdddab9df5f6eb2fc8573ba16c938fde856
location: src/engine/topology/run.rs:1791
provenance: pre_existing
first_bad:
guard: the next change to the offer checks in offer_amendment, with a test that resumes an offer composed from one copy of a run on a diverged copy
---

# An offer composed from one copy of a run passes on a diverged copy

## Failure sequence

1. A run's directory exists as two copies that went on separately: their logs share the
   `run_started` record and differ after it.
2. An offer is composed from one copy and resumed on the other.
3. `TopologyRun::offer_amendment` refuses an offer composed from another log only when the
   `run_started` it was composed from is not this log's (`src/engine/topology/run.rs:1790-1802`), so
   the shared record passes.
4. The entry comparison that #476 added (`src/engine/topology/run.rs:1803-1824`) refuses only where
   the entry the offer read for a task differs from this log's entry for it, so copies that differ
   elsewhere pass, and the amendment is offered to the fold of a log it was not composed from.

Reasoned, not run: the note records no witness. It is the second of the three notes that ruling
r197's continuation 1, section 7, sends to the next findings pull request
(`~/selfhost-rulings-20261113/r197-pr466-followup-approach/decision-c1.md:156-160`; the note
`~/selfhost-kit/evidence-unfiled/pr466-followup-c1-notes.md`). Continuation 2 drops it from #476's
work as "a limit of G1", and it "stays as c1's note for the next findings pull request"
(`~/selfhost-rulings-20261113/r197-pr466-followup-approach/decision-c2.md:170`). The note gives no
grade: filed here at P3, as a reasoned gap with no wrong result witnessed. The `run_started` check
is older than #476: #476's base `a8f97aab` holds it.

## On master

At `d62550f1` the first refusal is `composed_from.filter(...)` against the fold's `started()`
(`src/engine/topology/run.rs:1790-1791`), and the second reads the fold's registry and compares
each read entry with `if held != read` (`src/engine/topology/run.rs:1803-1808`).

## What the change that takes this up should do

Decide whether an offer may be resumed on a copy of the run it was composed from, and if not,
refuse it by something the copies do not share. Hold the decision with a test that composes an
offer from one copy of a run and resumes it on a diverged copy.
