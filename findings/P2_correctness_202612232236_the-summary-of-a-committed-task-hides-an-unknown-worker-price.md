---
id: PR809-COMMITTED-WORKER-FLOOR
severity: P2
disposition: deferred
category: correctness
pr: 809
reviewed_sha: 006f1c33e28380e7b6454bada3c9848fd56bd98a
location: src/engine/report/render.rs:86
provenance: pre_existing
first_bad:
guard: the change that has the summary line of a committed task mark a worker's price that is not complete
---

## Failure sequence

Established by reading, not by a run.

1. An attempt ends without a worker's price: it was interrupted, or its charge holds none.
2. A later attempt of the same task reports 0.50 and commits.
3. The summary that `run` and `resume` print shows the worker's price as `$0.5000`. The ledger
   prints `$0.5000?` for the same task.

## What the change that takes this up should do

Have the summary line ask `TaskReport::cost_incomplete`, as the ledger does, and print the same mark
for the worker's price as it prints for the reviews'.
