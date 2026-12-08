---
id: PR472-DRY-RUN-OMITS-TASK-CEILING-STEP
severity: P2
disposition: deferred
category: correctness
pr: 472
reviewed_sha: d24a9067c2bbd5160960e2ff9304d58f4f343e0e
location: src/amend.rs:348
provenance: pre_existing
first_bad:
guard: an amend test whose schema-4 run is stopped at a task ceiling, asserting that the dry run's not-checked line names [budgets] task_usd as the ceiling that stopped the run
---

## Failure sequence

A schema-4 run stops at its task ceiling. `upstroke amend <run> <file> --dry-run` answers that the run is stopped "(at its budget)", then gives the plain resume command and the note under it, and names neither the ceiling that stopped the run nor the key to raise; the run-end report names `[budgets] task_usd`. An operator who follows the dry run's answer alone resumes with the task ceiling unchanged, and the run stops again at that task ceiling. #472's frontier reviewer showed this at #472's head: the end-to-end task-ceiling test without its `task_usd` raise stopped again at the task ceiling of 0.01, and `t2` was not committed. The words "(at its budget)" are the base's (`stopped_reason`), so this is not #472's regression.

## What the change that takes this up should do

Name the ceiling that stopped the run in the dry run's not-checked line, from the stop record's kind, as the run-end report does (`[budgets] task_usd` or `[budgets] run_usd`). Add the guard this file names. Then delete this file.
