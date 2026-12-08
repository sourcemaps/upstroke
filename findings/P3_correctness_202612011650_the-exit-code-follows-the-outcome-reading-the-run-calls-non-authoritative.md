---
id: EXIT-CODE-FOLLOWS-THE-NON-AUTHORITATIVE-OUTCOME
severity: P3
disposition: deferred
category: correctness
pr: TBD
reviewed_sha: 5bd9f5dd5a691af03b9b6d0c88d87aa43e36bc07
location: src/main.rs:552
provenance: pre_existing
first_bad:
guard: the next change to how a schema-4 run's outcome reaches the command's exit status, or to `RunReport::from_topology`
---

# The exit code follows the outcome reading the run itself calls non-authoritative

## Failure sequence

1. `upstroke run` and `upstroke resume` hand the engine's `RunReport` to `finish`
   (`src/main.rs:445`, `:468`), which prints it and maps `report.outcome()` to the exit status:
   Complete 0, Parked 2, BudgetExceeded 3, Halted an error (`src/main.rs:552-562`).
2. For a schema-4 run, the report is built by `RunReport::from_topology`
   (`src/engine/topology/entry.rs:902`), and `RunReport::outcome` derives the outcome again from
   the report's rows by the sequential engine's rule: halted, then budget stop, then "any row
   `Parked`", else Complete (`src/engine/report.rs:172-182`).
3. The run's own outcome is a separate value, the `RunOutcome` that `drive` returned
   (`src/engine/topology/entry.rs:900`), which the fold derives with its own precedence
   (`src/topology/fold/outcome.rs:6-26`: Parked when any question is open, Complete when the
   fold's complete shape holds).
4. When the two differ, the engine pushes a warning that names the run's value and says
   "the run's `report.json` is the authority" (`src/engine/topology/entry.rs:904-910`), and returns
   the report unchanged. `finish` then exits on the report's reading, the one the warning has just
   called non-authoritative.

Once a run has finished, `from_topology` takes the halt and the budget stop from the recorded
outcome (`src/engine/report.rs:412-434`), so the two readings can differ only between Parked and
Complete: a row is `Parked` when its task has an open question and is neither `Merged` nor
`Failed`, or is `AwaitingInput` (`src/engine/report.rs:313-343`), while the fold reads Parked from
any open question at all.

**How each step is known.**

- **Read:** each step, from the code at `5bd9f5dd`, not run, and read again at `0a4de9c0`, whose
  line numbers are the ones cited here.
- **Not established:** that any log makes the two readings disagree. No such log was constructed.
  The warning branch at `entry.rs:904` is the code's own statement that a disagreement is
  anticipated.
- **Found by** the divisi leaf inventory of 2026-12-01 (lab note
  `proposals/2026-12-01-divisi-leaf-inventory.md`, §3 row V3), which listed the run outcome as one
  decision written three times: the fold's `derived_outcome`, its wrapper in
  `src/engine/topology/closure.rs:17`, and `RunReport::outcome`.

## Why P3 correctness

The defect is a disagreement between two derivations, one of them detected and announced, with no
log yet shown to trigger it. If a log is found where they disagree, the exit status a script or CI
step reads is wrong for that run, and the grade should be read again.

## Related, not the same

- `SWEEP-FOLD-OUTCOME-ADMISSIBILITY-NOT-REFUSED`
  (`findings/P3_correctness_202609061326_the-fold-admits-dispatches-its-own-predicate-refuses.md`):
  another place where the fold's predicate and a second reading of the same decision differ. That
  one is about admission, this one about outcome.

## What the change that takes this up should do

- One outcome decides a schema-4 run's exit status, and it is the one the warning names as the
  authority.
- If the report's own reading is kept, for display or for the sequential engine, then a
  disagreement stays observable as the warning does now, and a test holds the exit status to the
  run's outcome.
