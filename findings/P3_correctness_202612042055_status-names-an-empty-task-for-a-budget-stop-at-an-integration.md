---
id: STATUS-BUDGET-STOP-LINE-NAMES-NO-TASK-AT-AN-INTEGRATION
severity: P3
disposition: deferred
category: correctness
pr: 466
reviewed_sha: a35414eaebb7702236dec753cfd975bbbc70fd7b
location: src/engine/report.rs:1200
provenance: undetermined
first_bad:
guard: a report test whose log ends in a budget_exceeded record with a null key, asserting that the stop line names no empty task
---

# Status names an empty task for a budget stop at an integration

## Failure sequence

1. A run's spend reaches its run ceiling while a task's candidate waits to be integrated.
2. The integration branch refuses to integrate it and writes the stop with no task:
   `budget_exceeded(epoch, breach, None)` (`src/engine/topology/select.rs:358`), a
   `budget_exceeded` record whose `key` is null.
3. The report takes the stop's task as the record's key, displayed, or else an empty string
   (`src/engine/report.rs:426-429`).
4. `upstroke status` prints the ledger line `stopped by [budgets] run_usd = $0.0100 before`, then
   an empty code span where a task's name belongs, then `(§13)` (`src/engine/report.rs:1198-1202`).

Seen twice on one run, the real `upstroke resume --amend` run of 2026-12-01, run
`01M8SWV96GKAGDYQBXJWH8N9H6`, on an engine built from master `a35414ea`, #466's merge (the note
`~/selfhost-kit/evidence-unfiled/amend-realrun-budget-stop-line-names-no-task.md`). The run's log
holds two `budget_exceeded` records with `"budget":"run"` and `"key":null`, at limits of $0.01 and
$0.25 (`~/selfhost-amend-realrun-20261201/evidence/before/events.jsonl`, lines 6 and 15). After
each, `status` printed the stop line with an empty task:
`~/selfhost-amend-realrun-20261201/evidence/stop1/status.txt:23`, at `run_usd = $0.0100`, and
`~/selfhost-amend-realrun-20261201/evidence/before/status.txt:25`, at `run_usd = $0.2500`. The note
records that the run-end report's outcome line names no task at either stop and that `report.json`'s
`budget_stop` holds none, so only `status` shows the empty name; that was not re-read here.

## On master

At `d62550f1` a stop with no task is the documented integration branch, not a bad record:
`docs/internals/engine/topology/select.md:698-699` reads "`key` is `None` where no task's next
attempt was refused, which is the integration branch and only it." The ledger line is written for
every folded stop, with the task as the report took it (`src/engine/report.rs:1198-1202`). The
note gives no first bad commit. Its reading, *Inferred, not established*: the format line was
written for the dispatch branch, where a key is always present, and the integration branch's
`None` reached it through `unwrap_or_default`. These readings are not exhaustive.

## What the change that takes this up should do

Decide what the line says for a stop at an integration; the note leaves open naming the candidate's
task ("before integrating" it) or dropping the "before" clause. Keep the line for a stop that
names a task as it is, and hold the case with a report test whose log ends in a `budget_exceeded`
record with a null `key`, asserting that the stop line names no empty task.
