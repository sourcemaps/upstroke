---
id: VALIDATE-ACCEPTS-RESERVED-REPAIR-IDS
severity: P3
disposition: deferred
category: correctness
pr: TBD
reviewed_sha: 5bd9f5dd5a691af03b9b6d0c88d87aa43e36bc07
location: src/validate/graph.rs:16
provenance: pre_existing
first_bad:
guard: the next change to `upstroke validate`'s plan checks or to the registry's id refusals
---

# `upstroke validate` accepts a task id a topology run refuses as reserved

## Failure sequence

1. A plan names a task `merge-fix-0001-alpha`, for example with an explicit `id=` annotation.
2. `upstroke validate` checks the plan graph for duplicate ids, unknown dependencies, cycles and
   artifact wiring (`src/validate/graph.rs:16-44`). Nothing in `src/validate.rs` or
   `src/validate/` reads the registry's reserved namespace. The plan validates.
3. `upstroke run` derives the task registry from the plan when it builds the run record
   (`src/engine/topology/entry.rs:826-832`). `keys_by_display_id` refuses any id
   `is_reserved_display_id` accepts (`src/topology/registry.rs:465-469`), which is the
   `merge-fix-` prefix in any ASCII case, then at least four digits and a `-`
   (`:264-273`). That is the namespace `repair_display_id` writes merge-repair tasks into
   (`:257-262`). The run is refused: "the run record does not derive a task registry".

The same split holds for the other refusals the two places share: duplicate ids and unknown
dependencies are checked in both (`src/validate/graph.rs:18-31`, `src/topology/registry.rs:471-475`
and `:333`), and only the reserved namespace is checked in one.

**How each step is known.**

- **Read:** each step, from the code at `5bd9f5dd`, not run, and read again at `0a4de9c0`, whose
  line numbers are the ones cited here.
- **Not established:** whether the plan adapter's slug rule can produce a reserved id from a
  heading alone (`src/plan/markdown/assemble.rs:64-92`), and whether anything is written to disk
  before the refusal in step 3.
- **Found by** the divisi leaf inventory of 2026-12-01 (lab note
  `proposals/2026-12-01-divisi-leaf-inventory.md`, §3 row V5).

## Why P3 correctness

The run refuses the plan before any agent runs, so nothing is spent on an agent; the cost is a plan
that `validate` reports clean and `run` then rejects.

## What the change that takes this up should do

- `upstroke validate` refuses every id a topology run's registry refuses, by calling the same
  predicate, with a test on a `merge-fix-NNNN-` id in at least two letter cases.
