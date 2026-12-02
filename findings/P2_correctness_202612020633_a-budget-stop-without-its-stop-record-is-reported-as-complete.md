---
id: PR472-UNRECORDED-BUDGET-STOP-RENDERS-COMPLETE
severity: P2
disposition: deferred
category: correctness
pr: 472
reviewed_sha: a45557050d4fb01e9395ad749312f66e18e3939f
location: src/engine/report.rs:1070
provenance: pre_existing
first_bad: 35558b22b
guard: a report test whose log ends in a budget_exceeded run_finished with no budget_exceeded stop record, asserting that neither the report nor upstroke status says the run is complete
---

## Failure sequence

A run log holds a `run_finished` whose outcome is `budget_exceeded`, and no `budget_exceeded` stop record before it. #472's frontier reviewer wrote such a log by hand, at schema 2, and ran `upstroke status` on it: it printed `run complete: 0 task(s) committed on review` and no resume command. `RunReport::outcome()` (`src/engine/report.rs:172`) returns `BudgetExceeded` only when a stop record was folded; with none and no parked task it returns `Complete`, so the report's budget branch (`src/engine/report.rs:1070`) is never reached, and the outcome the log's `run_finished` records is not read. #472's head `a4555705` and its base `4c58f99f` print the same, and the test `a_run_budget_stops_the_run_exactly_once_and_survives_replay`, with the stop record taken out of its log, fails on both. No engine writes such a log: the stop record and the budget outcome arrived together in `35558b22b`, and every budget stop since writes the record before the outcome. Only a log edited by hand or damaged reaches this.

## What the change that takes this up should do

Choose one reading of such a log and test it. Either the report and `upstroke status` read the outcome `run_finished` records when the fold found no stop record, and say the run stopped at a budget whose kind is not recorded, with its resume command; or the replay that reads a schema-1 to 3 log, `events::replay` (`src/events/mod.rs:1176`), which `upstroke status` calls (`src/status.rs:166`), refuses the log as inconsistent. The schema-4 fold already refuses a `run_finished` whose outcome is not the one it derives (`check_run_finished`, `src/topology/fold/check_end.rs:242`), and it never reads a schema-2 log. Add the guard this file names. Then delete this file.
